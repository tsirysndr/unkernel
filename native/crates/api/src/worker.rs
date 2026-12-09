// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use anyhow::{Context, Result, bail};
use rustix::process::{Pid, Signal, kill_process_group};
use std::{
    fs::File, os::unix::process::ExitStatusExt, path::PathBuf, process::Stdio, time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::{mpsc, oneshot},
};

pub(crate) const MAX_INPUT: usize = 65536;

#[derive(clap::Args)]
pub struct Worker {
    #[arg(long)]
    lock: PathBuf,
    #[arg(long)]
    bsdkrun_state: Option<PathBuf>,
    #[arg(last = true, required = true)]
    argv: Vec<String>,
}

pub(crate) struct Request {
    pub op: u8,
    pub data: Vec<u8>,
    pub reply: oneshot::Sender<Result<()>>,
}

// Only the worker signals the guest. Its child PID cannot be reused until the
// worker reaps it. Losing the daemon closes the pipe, including during pause.
impl Worker {
    pub async fn run(self) -> Result<u8> {
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&self.lock)?;
        lock.try_lock().context("machine already has a worker")?;
        if let Some(state) = self.bsdkrun_state {
            return crate::bsdkrun::run(state, self.argv).await;
        }
        let ready = tempfile::tempdir()?;
        let marker = ready.path().join("checkpoint");
        let mut guest = Command::new(std::env::current_exe()?)
            .args(self.argv)
            .env("UNKERNEL_API_CHECKPOINT_READY", &marker)
            .env(
                "UNKERNEL_API_BOOT_SPACING",
                self.lock.with_file_name("boot-spacing-seconds"),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::from(std::io::stderr().as_fd().try_clone_to_owned()?))
            .stderr(Stdio::inherit())
            .process_group(0)
            .kill_on_drop(true)
            .spawn()?;
        use std::os::fd::AsFd;
        let pid = Pid::from_raw(guest.id().context("missing guest pid")? as i32)
            .context("invalid guest pid")?;
        let mut input = guest.stdin.take().unwrap();
        let (tx, mut rx) = mpsc::channel::<Vec<u8>>(8);
        tokio::spawn(async move {
            while let Some(data) = rx.recv().await {
                if input.write_all(&data).await.is_err() {
                    break;
                }
            }
        });
        let mut tx = Some(tx);
        let (requests, mut commands) = mpsc::channel(1);
        tokio::spawn(async move {
            let mut pipe = tokio::io::stdin();
            while let Ok(op) = pipe.read_u8().await {
                let Ok(len) = pipe.read_u32().await else {
                    break;
                };
                if len as usize > MAX_INPUT {
                    break;
                }
                let mut data = vec![0; len as usize];
                if pipe.read_exact(&mut data).await.is_err()
                    || requests.send((op, data)).await.is_err()
                {
                    break;
                }
            }
        });
        let mut replies = tokio::io::stdout();
        loop {
            let request = tokio::select! {
                status = guest.wait() => return Ok(code(status?)),
                request = commands.recv() => request,
            };
            let mut stopping = false;
            let result: Result<()> = match request {
                Some((b'i', data)) => tx.as_ref().context("console input closed").and_then(|tx| {
                    tx.try_send(data)
                        .map_err(|_| anyhow::anyhow!("console busy or closed"))
                }),
                Some((b'e', _)) => {
                    tx.take();
                    Ok(())
                }
                Some((b'p', _)) => kill_process_group(pid, Signal::STOP).map_err(Into::into),
                Some((b'r', _)) => kill_process_group(pid, Signal::CONT).map_err(Into::into),
                Some((b'c', _)) if marker.is_file() => {
                    rustix::process::kill_process(pid, Signal::USR1).map_err(Into::into)
                }
                Some((b'c', _)) => Err(anyhow::anyhow!("checkpoint handler is not ready")),
                Some((b's', _)) | None => {
                    stopping = true;
                    Ok(())
                }
                _ => Err(anyhow::anyhow!("unknown worker operation")),
            };
            let answer = result.map_or_else(|e| format!("{e}\n"), |_| "ok\n".into());
            if replies.write_all(answer.as_bytes()).await.is_err()
                || replies.flush().await.is_err()
                || stopping
            {
                let _ = kill_process_group(pid, Signal::CONT);
                let _ = kill_process_group(pid, Signal::TERM);
                if let Ok(status) = tokio::time::timeout(Duration::from_secs(5), guest.wait()).await
                {
                    return Ok(code(status?));
                }
                let _ = kill_process_group(pid, Signal::KILL);
                return Ok(code(guest.wait().await?));
            }
        }
    }
}

pub(crate) fn code(status: std::process::ExitStatus) -> u8 {
    status
        .code()
        .or_else(|| status.signal().map(|n| 128 + n))
        .unwrap_or(1) as u8
}

pub(crate) fn control(
    mut pipe: tokio::process::ChildStdin,
    replies: tokio::process::ChildStdout,
) -> mpsc::Sender<Request> {
    let (tx, mut rx) = mpsc::channel::<Request>(16);
    tokio::spawn(async move {
        let mut replies = BufReader::new(replies).lines();
        while let Some(request) = rx.recv().await {
            let transfer = async {
                pipe.write_u8(request.op).await?;
                pipe.write_u32(request.data.len() as u32).await?;
                pipe.write_all(&request.data).await?;
                replies
                    .next_line()
                    .await?
                    .context("worker closed control channel")
            };
            match tokio::time::timeout(Duration::from_secs(5), transfer).await {
                Ok(Ok(line)) => {
                    let _ = request.reply.send(if line == "ok" {
                        Ok(())
                    } else {
                        Err(anyhow::anyhow!(line))
                    });
                }
                _ => {
                    let _ = request
                        .reply
                        .send(Err(anyhow::anyhow!("worker control connection lost")));
                    break;
                }
            }
        }
    });
    tx
}

pub(crate) async fn request(tx: &mpsc::Sender<Request>, op: u8, data: Vec<u8>) -> Result<()> {
    let (reply, rx) = oneshot::channel();
    if tx.try_send(Request { op, data, reply }).is_err() {
        bail!("worker busy or stopped")
    }
    rx.await.context("worker stopped")?
}
