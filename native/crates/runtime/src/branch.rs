// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use crate::{Event, InputSender};
use anyhow::{Result, ensure};
use std::{ffi::OsString, os::unix::ffi::OsStringExt, path::PathBuf};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    sync::oneshot,
};

pub(crate) struct Capture {
    pub destination: PathBuf,
    pub reply: oneshot::Sender<Result<()>>,
}

async fn capture(stream: &mut UnixStream, sender: &InputSender) -> Result<()> {
    let len = stream.read_u32().await? as usize;
    ensure!((1..=65536).contains(&len), "invalid checkpoint path length");
    let mut bytes = vec![0; len];
    stream.read_exact(&mut bytes).await?;
    let destination = PathBuf::from(OsString::from_vec(bytes));
    ensure!(
        destination.is_absolute(),
        "expected an absolute checkpoint path"
    );
    let (reply, done) = oneshot::channel();
    sender
        .tx
        .send(Event::Branch(Capture { destination, reply }))
        .await
        .map_err(|_| anyhow::anyhow!("guest exited"))?;
    sender.wake.notify(2)?;
    done.await?
}

pub(crate) fn listen(socket: PathBuf, sender: InputSender) -> Result<()> {
    let listener = UnixListener::bind(&socket)?;
    eprintln!("Live branch socket: {}", socket.display());
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = sender.tx.closed() => break,
                connection = listener.accept() => {
                    let Ok((mut stream, _)) = connection else {break};
                    let result = capture(&mut stream, &sender).await;
                    let message = result.map_or_else(|e| format!("error: {e:#}"), |_| "ok".into());
                    let _ = stream.write_all(message.as_bytes()).await;
                }
            }
        }
    });
    Ok(())
}
