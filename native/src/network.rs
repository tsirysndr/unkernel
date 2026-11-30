// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use anyhow::{Context, Result, bail};
use clap::ValueEnum;
use std::{
    fs, io,
    os::unix::net::UnixStream,
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, ValueEnum, PartialEq, Eq)]
pub enum Backend {
    Qemu,
    Gvproxy,
    None,
}

// Keep the helper alive until boot returns. Reap it before removing the
// private socket directory, including when a later boot step fails.
pub struct Network {
    child: Child,
    _dir: tempfile::TempDir,
}

impl Drop for Network {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub async fn connect(
    backend: Backend,
    external: Option<&Path>,
) -> Result<(Option<Network>, Option<UnixStream>)> {
    if let Some(path) = external {
        return Ok((
            None,
            Some(UnixStream::connect(path).with_context(|| format!("connect {}", path.display()))?),
        ));
    }
    if backend == Backend::None {
        return Ok((None, None));
    }
    // A short path fits sockaddr_un even on hosts with long TMPDIR names.
    let dir = tempfile::Builder::new()
        .prefix("unkernel-net-")
        .tempdir_in("/tmp")?;
    let path = dir.path().join("ethernet.sock");
    let mut cmd = match backend {
        Backend::Qemu => {
            let mut cmd = Command::new("qemu-system-aarch64");
            cmd.args([
                "-machine",
                "none",
                "-nodefaults",
                "-display",
                "none",
                "-monitor",
                "none",
                "-serial",
                "none",
                "-netdev",
                "user,id=outside",
                "-netdev",
            ])
            .arg(format!(
                "stream,id=inside,server=on,addr.type=unix,addr.path={}",
                path.display()
            ))
            .args([
                "-netdev",
                "hubport,id=wan,hubid=0,netdev=outside",
                "-netdev",
                "hubport,id=lan,hubid=0,netdev=inside",
            ]);
            cmd
        }
        Backend::Gvproxy => {
            // gvproxy serves DNS on its primary address. Answer ARP for the
            // project's default route too, so static guest images work as-is.
            let config = dir.path().join("gvproxy.yaml");
            fs::write(
                &config,
                "stack:\n  subnet: 10.0.2.0/24\n  gatewayIP: 10.0.2.3\n  gatewayVirtualIPs: [10.0.2.2]\n  dhcpStaticLeases:\n    10.0.2.15: '5a:94:ef:e4:0c:ee'\n",
            )?;
            let mut cmd = Command::new("gvproxy");
            cmd.arg("-config")
                .arg(config)
                .arg("-listen-qemu")
                .arg(format!("unix://{}", path.display()));
            cmd
        }
        Backend::None => unreachable!(),
    };
    let child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .with_context(|| {
            format!(
                "start {} (required for --net {})",
                cmd.get_program().to_string_lossy(),
                backend.to_possible_value().unwrap().get_name()
            )
        })?;
    let mut network = Network { child, _dir: dir };
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = network.child.try_wait()? {
            bail!("{backend:?} exited during network startup ({status})");
        }
        match UnixStream::connect(&path) {
            Ok(stream) => return Ok((Some(network), Some(stream))),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) && Instant::now() < deadline =>
            {
                tokio::time::sleep(Duration::from_millis(25)).await
            }
            Err(e) => return Err(e).context("connect to network helper"),
        }
    }
}
