// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use crate::{store::Live, terminals::frame};
use anyhow::{Result, bail, ensure};
use serde_json::json;
use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    io::AsyncWriteExt,
    net::UnixStream,
    sync::watch,
    time::{sleep, timeout},
};
use unkernel_vsock::tty;

type Sample = Option<(Instant, Arc<String>)>;
pub(crate) type Feed = watch::Sender<Sample>;

pub(crate) fn subscribe(live: &mut Live, os: Option<&'static str>) -> watch::Receiver<Sample> {
    if let Some(feed) = &live.monitor
        && feed.receiver_count() > 0
    {
        return feed.subscribe();
    }
    let recent = live
        .monitor
        .as_ref()
        .and_then(|feed| feed.borrow().clone())
        .filter(|(at, _)| at.elapsed() < Duration::from_secs(15));
    let (tx, rx) = watch::channel(recent);
    live.monitor = Some(tx.clone());
    let path = live.sockets.path().join("tty.sock");
    let lease = live.access.terminal();
    tokio::spawn(async move {
        let _lease = lease;
        let work = async {
            let mut delay = Duration::from_millis(250);
            loop {
                if let Err(error) = collect(&path, os, &tx).await {
                    if !path.parent().is_some_and(Path::is_dir) {
                        break;
                    }
                    tx.send_replace(Some((
                        Instant::now(),
                        Arc::new(json!({"error":error.to_string()}).to_string()),
                    )));
                }
                sleep(delay).await;
                delay = (delay * 2).min(Duration::from_secs(2));
            }
        };
        tokio::select! { _ = tx.closed() => (), _ = work => () }
    });
    rx
}

struct Shell {
    socket: UnixStream,
    buffer: Vec<u8>,
}
impl Shell {
    async fn read(&mut self) -> Result<()> {
        let (kind, data) = frame(&mut self.socket).await?;
        match kind {
            2 | 8 => self.buffer.extend(data.into_iter().filter(|&c| c != b'\r')),
            4 | 5 => bail!("Guest monitor shell closed"),
            _ => (),
        }
        ensure!(
            self.buffer.len() <= 1024 * 1024,
            "Guest monitor output too large"
        );
        Ok(())
    }
    async fn send(&mut self, text: &str) -> Result<()> {
        let [lo, hi] = u16::try_from(text.len())?.to_le_bytes();
        self.socket.write_all(&[2, 0, lo, hi]).await?;
        self.socket.write_all(text.as_bytes()).await?;
        Ok(())
    }
    async fn line(&mut self) -> Result<String> {
        loop {
            if let Some(n) = self.buffer.iter().position(|&c| c == b'\n') {
                let line = self.buffer.drain(..=n).collect::<Vec<_>>();
                return Ok(String::from_utf8_lossy(&line[..n]).into_owned());
            }
            self.read().await?;
        }
    }
    async fn wait(&mut self, marker: &str) -> Result<()> {
        while self.line().await? != marker {}
        Ok(())
    }
    async fn setup(&mut self, os: Option<&str>) -> Result<()> {
        let request = if os == Some("Linux") {
            tty::process(
                &[
                    "/bin/sh".into(),
                    "-c".into(),
                    include_str!("monitor.sh").into(),
                ],
                "",
                None,
                None,
                None,
                None,
            )?
        } else {
            tty::process(&[], "", None, Some(30 << 16 | 240), None, None)?
        };
        self.socket.write_all(&request).await?;
        let (kind, data) = frame(&mut self.socket)
            .await
            .map_err(|_| anyhow::anyhow!("Waiting for the guest console service to start…"))?;
        tty::opened(kind, &data)?;
        if os == Some("Linux") {
            return self.wait("UKMON_READY").await;
        }
        loop {
            self.read().await?;
            let text = String::from_utf8_lossy(&self.buffer);
            let mut chars = text.chars().peekable();
            let mut visible = String::new();
            while let Some(c) = chars.next() {
                if c == '\x1b' && chars.next_if_eq(&'[').is_some() {
                    chars.by_ref().find(|c| ('@'..='~').contains(c));
                } else {
                    visible.push(c);
                }
            }
            if visible.trim_end().ends_with("login:") {
                self.buffer.clear();
                self.send(if os == Some("XNU") {
                    "mac\r"
                } else {
                    "unkernel\r"
                })
                .await?;
            } else if visible.trim_end().ends_with(['$', '#', '%', '⇒']) {
                self.buffer.clear();
                break;
            }
        }
        // Canonical PTYs (particularly OpenBSD) can drop a large paste. Encode
        // line breaks and acknowledge bounded chunks, including on older images.
        self.send(concat!(r#"exec /bin/sh -c 'stty -echo; echo UKMON_SCRIPT; s=; while IFS= read -r l && [ -n "$l" ]; do s="$s$l"; echo UKMON_NEXT; done; exec /bin/sh -c "$(printf "%b" "$s")"'"#, "\r")).await?;
        self.wait("UKMON_SCRIPT").await?;
        let encoded = include_str!("monitor.sh")
            .replace('\\', "\\\\")
            .replace('\n', "\\n");
        for chunk in encoded.as_bytes().chunks(224) {
            self.send(&format!("{}\n", std::str::from_utf8(chunk)?))
                .await?;
            self.wait("UKMON_NEXT").await?;
        }
        self.send("\n").await?;
        self.wait("UKMON_READY").await
    }
    async fn sample(&mut self) -> Result<Vec<String>> {
        self.send("sample\n").await?;
        self.wait("UKMON_BEGIN").await?;
        let mut rows = Vec::new();
        let mut size = 0;
        loop {
            let line = self.line().await?;
            if line == "UKMON_END" {
                return Ok(rows);
            }
            size += line.len() + 1;
            ensure!(size <= 1024 * 1024, "Guest monitor sample too large");
            rows.push(line);
        }
    }
}
async fn collect(path: &Path, os: Option<&str>, tx: &Feed) -> Result<()> {
    let mut shell = Shell {
        socket: UnixStream::connect(path).await?,
        buffer: Vec::new(),
    };
    let limit = Duration::from_secs(60);
    timeout(limit, shell.setup(os)).await??;

    loop {
        let lines = timeout(limit, shell.sample()).await??;
        let time = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_millis();
        let sample = json!({"lines": lines, "time": time}).to_string();
        tx.send_replace(Some((Instant::now(), Arc::new(sample))));
        sleep(Duration::from_millis(2500)).await;
    }
}
