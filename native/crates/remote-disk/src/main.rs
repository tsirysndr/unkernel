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
}

#[tokio::main]
async fn main() -> io::Result<()> {
    let args = Args::parse();
    let listener = TcpListener::bind(args.listen).await?;
    #[cfg(feature = "s3")]
    if let Some(disk) = args.export.s3().await? {
        eprintln!("Serving ukdisk://{}", listener.local_addr()?);
        return serve(listener, disk).await;
    }
    let disk = args.export.file()?;
    eprintln!("Serving ukdisk://{}", listener.local_addr()?);
    serve(listener, disk).await
}
