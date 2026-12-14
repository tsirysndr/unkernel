// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use std::{env, io, net::SocketAddr};
use tokio::net::TcpListener;
use unkernel_remote_disk::{FileBackend, serve};

#[tokio::main]
async fn main() -> io::Result<()> {
    let mut args = env::args_os().skip(1);
    let usage = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "usage: unkernel-remote-disk IMAGE [--write] [--listen IP:PORT]",
        )
    };
    let image = args.next().ok_or_else(usage)?;
    let mut writable = false;
    let mut addr: SocketAddr = "127.0.0.1:10809".parse().unwrap();
    while let Some(arg) = args.next() {
        if arg == "--write" {
            writable = true;
        } else if arg == "--listen" {
            addr = args
                .next()
                .and_then(|s| s.to_str()?.parse().ok())
                .ok_or_else(usage)?;
        } else {
            return Err(usage());
        }
    }
    let disk = FileBackend::open(image, writable)?;
    let listener = TcpListener::bind(addr).await?;
    eprintln!("Serving ukdisk://{}", listener.local_addr()?);
    serve(listener, disk).await
}
