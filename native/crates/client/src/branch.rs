// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use anyhow::{Context, Result, ensure};
use std::{os::unix::ffi::OsStrExt, path::Path};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
};

/// Capture a running guest into a new checkpoint, waiting for atomic publication.
pub async fn capture(socket: &Path, destination: &Path) -> Result<()> {
    let path = std::path::absolute(destination)?;
    let bytes = path.as_os_str().as_bytes();
    let mut stream = UnixStream::connect(socket)
        .await
        .context("connect to running branchable guest")?;
    stream.write_u32(bytes.len().try_into()?).await?;
    stream.write_all(bytes).await?;
    let mut reply = String::new();
    stream.take(65536).read_to_string(&mut reply).await?;
    ensure!(reply == "ok", "branch capture failed: {reply}");
    Ok(())
}
