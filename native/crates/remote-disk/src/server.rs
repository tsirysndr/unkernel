// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use super::*;
use std::{sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::Semaphore,
    time::timeout,
};

/// Serve one backend. Each connection executes requests in wire order.
pub async fn serve(listener: TcpListener, backend: impl Backend) -> io::Result<()> {
    let backend = Arc::new(backend);
    let connections = Arc::new(Semaphore::new(64));
    let writer = Arc::new(Semaphore::new(1));
    loop {
        let slot = connections.clone().acquire_owned().await.unwrap();
        let (stream, _) = listener.accept().await?;
        let backend = backend.clone();
        let writer = writer.clone();
        tokio::spawn(async move {
            let _slot = slot;
            if stream.set_nodelay(true).is_ok() {
                let (read, write) = stream.into_split();
                let _ = session(read, write, backend, writer).await;
            }
        });
    }
}

pub(crate) async fn session(
    mut read: impl tokio::io::AsyncRead + Unpin,
    mut write: impl tokio::io::AsyncWrite + Unpin,
    backend: Arc<impl Backend>,
    writer: Arc<Semaphore>,
) -> io::Result<()> {
    let mut hello = [0; 9];
    timeout(Duration::from_secs(10), read.read_exact(&mut hello)).await??;
    if &hello[..8] != MAGIC || hello[8] > 1 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let writable = hello[8] == 1;
    let lease = if writable && backend.writable() {
        writer.try_acquire().ok()
    } else {
        None
    };
    let status = if writable && !backend.writable() {
        DENIED
    } else if writable && lease.is_none() {
        BUSY
    } else {
        OK
    };
    let size = backend.size();
    let mut greeting = [0; 17];
    greeting[..8].copy_from_slice(MAGIC);
    greeting[8] = status;
    greeting[9..].copy_from_slice(&size.to_be_bytes());
    write.write_all(&greeting).await?;
    check(status)?;
    let mut buf = Vec::new();
    let mut reply = tokio::io::BufWriter::with_capacity(16 * 1024, write);
    loop {
        let mut header = [0; 13];
        // Idle disks may stay attached indefinitely. Bound incomplete requests.
        let filled = read.read(&mut header).await?;
        if filled == 0 {
            return Ok(());
        }
        if filled < header.len() {
            timeout(
                Duration::from_secs(30),
                read.read_exact(&mut header[filled..]),
            )
            .await??;
        }
        let op = header[0];
        let offset = u64::from_be_bytes(header[1..9].try_into().unwrap());
        let len = u32::from_be_bytes(header[9..].try_into().unwrap()) as usize;
        if len > MAX || !matches!(op, READ | WRITE | FLUSH) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        buf.resize(len, 0);
        if op == WRITE {
            timeout(Duration::from_secs(30), read.read_exact(&mut buf)).await??;
        }
        let status = if offset.checked_add(len as u64).is_none_or(|end| end > size)
            || (op == FLUSH && (offset != 0 || len != 0))
        {
            INVALID
        } else if op == FLUSH && !writable {
            OK
        } else if op == WRITE && !writable {
            DENIED
        } else {
            let result = match op {
                READ => backend.read(offset, std::mem::take(&mut buf)).await,
                WRITE => backend.write(offset, std::mem::take(&mut buf)).await,
                _ => backend.flush().await.map(|()| std::mem::take(&mut buf)),
            };
            match result {
                Ok(returned) if op != READ || returned.len() == len => {
                    buf = returned;
                    OK
                }
                _ => FAILED,
            }
        };
        timeout(Duration::from_secs(30), async {
            reply.write_all(&[status]).await?;
            if op == READ && status == OK {
                reply.write_all(&buf).await?;
            }
            reply.flush().await
        })
        .await??;
    }
}
