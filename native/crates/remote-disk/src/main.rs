// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

#[path = "bin/common/mod.rs"]
mod common;
use clap::Parser;
use std::{io, net::SocketAddr};
use tokio::net::TcpListener;
use unkernel_remote_disk::serve;

#[derive(Parser)]
struct Args {
    #[command(flatten)]
    export: common::Export,
    #[arg(long, default_value = "127.0.0.1:10809")]
    listen: SocketAddr,
    /// Serve one worker-managed connection using UKDISK_ATTACHMENT_TOKEN.
    #[arg(long)]
    attachment: bool,
}

#[tokio::main]
async fn main() -> io::Result<()> {
    let args = Args::parse();
    let listener = TcpListener::bind(args.listen).await?;
    if args.attachment {
        let token = std::env::var("UKDISK_ATTACHMENT_TOKEN").unwrap_or_default();
        if !args.listen.ip().is_loopback()
            || token.len() != 64
            || !token.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(io::Error::other(
                "attachment requires loopback and a 64-digit hex capability",
            ));
        }
        let port = listener.local_addr()?.port();
        #[cfg(feature = "postgres")]
        if let Some(disk) = args.export.postgres().await? {
            println!("{port}");
            return unkernel_remote_disk::serve_attachment(listener, disk, token.as_bytes()).await;
        }
        #[cfg(feature = "s3")]
        if let Some(disk) = args.export.s3().await? {
            println!("{port}");
            return unkernel_remote_disk::serve_attachment(listener, disk, token.as_bytes()).await;
        }
        let disk = args.export.file()?;
        println!("{port}");
        return unkernel_remote_disk::serve_attachment(listener, disk, token.as_bytes()).await;
    }
    #[cfg(feature = "postgres")]
    if let Some(disk) = args.export.postgres().await? {
        eprintln!("Serving ukdisk://{}", listener.local_addr()?);
        return serve(listener, disk).await;
    }
    #[cfg(feature = "s3")]
    if let Some(disk) = args.export.s3().await? {
        eprintln!("Serving ukdisk://{}", listener.local_addr()?);
        if let Some(dir) = &args.export.s3_journal {
            let buffered = unkernel_remote_disk::JournalBackend::open(disk, dir).await?;
            return serve(listener, buffered).await;
        }
        return serve(listener, disk).await;
    }
    let disk = args.export.file()?;
    eprintln!("Serving ukdisk://{}", listener.local_addr()?);
    serve(listener, disk).await
}
