// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use anyhow::{Context, Result, ensure};
use std::{
    os::{fd::OwnedFd, unix::net::UnixStream},
    path::PathBuf,
    process::Stdio,
    time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(clap::Args, Default, serde::Serialize)]
#[group(id = "tailnet", multiple = true)]
#[serde(rename_all = "camelCase")]
pub struct Tailnet {
    /// Join a tailnet through the project's optional Node 24 networking helper.
    #[arg(long)]
    pub tailscale: bool,
    /// Node authentication key (also read from TS_AUTHKEY when Tailscale is selected).
    #[arg(long)]
    tailscale_authkey: Option<String>,
    /// File for the node's persistent identity.
    #[arg(long)]
    tailscale_state: Option<PathBuf>,
    /// Tailnet coordination server URL.
    #[arg(long)]
    tailscale_login_server: Option<String>,
    #[arg(long)]
    tailscale_hostname: Option<String>,
    /// Accept subnet routes advertised by peers.
    #[arg(long)]
    tailscale_accept_routes: bool,
    /// Route external traffic and DNS through this tailnet exit node.
    #[arg(long)]
    tailscale_exit_node: Option<String>,
}
impl Tailnet {
    pub fn enabled(&self) -> bool {
        self.tailscale
            || self.tailscale_authkey.is_some()
            || self.tailscale_state.is_some()
            || self.tailscale_login_server.is_some()
            || self.tailscale_hostname.is_some()
            || self.tailscale_accept_routes
            || self.tailscale_exit_node.is_some()
    }
    pub(super) async fn start(
        &self,
        wisp: &[String],
        mtu: Option<u16>,
    ) -> Result<(super::TailnetProcess, UnixStream)> {
        let relative = "js/node/tailnet-bridge.ts";
        let helper = std::env::var_os("UNKERNEL_TAILNET_HELPER")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let bundled = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../..")
                    .join(relative);
                if bundled.is_file() {
                    bundled
                } else {
                    PathBuf::from(relative)
                }
            });
        ensure!(
            helper.is_file(),
            "missing {} (set UNKERNEL_TAILNET_HELPER to the project's tailnet-bridge.ts)",
            helper.display()
        );
        let (guest, bridge) = UnixStream::pair()?;
        let child = std::process::Command::new("node")
            .arg(helper)
            .stdin(Stdio::from(OwnedFd::from(bridge.try_clone()?)))
            .stdout(Stdio::from(OwnedFd::from(bridge)))
            .spawn()
            .context("start Tailscale network helper (requires Node 24)")?;
        let child = super::TailnetProcess(child);
        guest.set_nonblocking(true)?;
        let mut stream = tokio::net::UnixStream::from_std(guest)?;
        let wisp = (!wisp.is_empty()).then_some(wisp);
        let config =
            serde_json::to_vec(&serde_json::json!({"tailnet": self, "wisp": wisp, "mtu": mtu}))?;
        ensure!(config.len() <= 65536, "Tailscale configuration too large");
        tokio::time::timeout(Duration::from_secs(15), async {
            stream.write_u32(config.len() as u32).await?;
            stream.write_all(&config).await?;
            ensure!(
                stream.read_u8().await? == 1,
                "invalid network helper greeting"
            );
            Ok::<(), anyhow::Error>(())
        })
        .await
        .context("Tailscale helper startup timeout")??;
        let guest = stream.into_std()?;
        guest.set_nonblocking(false)?;
        Ok((child, guest))
    }
}
