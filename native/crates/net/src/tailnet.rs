// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use anyhow::{Context, Result, ensure};
use std::{
    fs,
    io::ErrorKind,
    os::unix::fs::PermissionsExt,
    os::{fd::OwnedFd, unix::net::UnixStream},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(clap::Args, Default, serde::Serialize)]
#[group(id = "tailnet", multiple = true)]
#[serde(rename_all = "camelCase")]
pub struct Tailnet {
    /// Join a tailnet using the native Rust client.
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
        let helper = PathBuf::from(
            std::env::var_os("UNKERNEL_TAILNET_HELPER").context("missing helper override")?,
        );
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

    pub(crate) async fn native(&self) -> Result<super::user::overlay::Overlay> {
        let mut config = tailscale::Config {
            requested_hostname: Some(
                self.tailscale_hostname
                    .clone()
                    .unwrap_or_else(|| "unkernel".into()),
            ),
            ephemeral: self.tailscale_state.is_none(),
            accept_routes: self.tailscale_accept_routes,
            exit_node: self
                .tailscale_exit_node
                .as_deref()
                .map(str::parse)
                .transpose()?,
            // Identity rotation requires persisting the newly registered key before reuse.
            reauth_on_expiry: false,
            ..Default::default()
        };
        if let Some(url) = &self.tailscale_login_server {
            config.control_server_url = url.parse().context("invalid Tailscale login URL")?;
            ensure!(
                matches!(config.control_server_url.scheme(), "http" | "https")
                    && config.control_server_url.host().is_some(),
                "expected an http or https Tailscale login URL"
            );
            config.allow_http_key_fetch = config.control_server_url.scheme() == "http";
        }
        if let Some(path) = &self.tailscale_state {
            config.key_state = identity(path)?;
        }
        let auth = self
            .tailscale_authkey
            .clone()
            .or_else(|| std::env::var("TS_AUTHKEY").ok())
            .filter(|s| !s.is_empty());
        super::user::overlay::Overlay::new(config, auth).await
    }
}

// Reuse the SDK's machine and WireGuard keys. Keep old state files readable by both hosts.
fn identity(path: &Path) -> Result<tailscale::keys::PersistState> {
    let mut keys = tailscale::keys::PersistState::default();
    match fs::File::open(path) {
        Ok(file) => {
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
            let json: serde_json::Value = serde_json::from_reader(file)?;
            keys.machine_key = json["machineKey"]
                .as_str()
                .context("missing machineKey")?
                .parse()?;
            keys.node_key = json["nodeKey"]
                .as_str()
                .context("missing nodeKey")?
                .parse()?;
            if let Some(key) = json["networkLockKey"].as_str() {
                keys.network_lock_key = key.parse()?;
            }
            if let Some(key) = json["oldNodeKey"].as_str() {
                keys.old_node_key = Some(key.parse()?);
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {
            let dir = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
            serde_json::to_writer(
                &mut tmp,
                &serde_json::json!({
                    "machineKey": keys.machine_key, "nodeKey": keys.node_key,
                    "discoKey": tailscale::keys::DiscoPrivateKey::random(),
                    "networkLockKey": keys.network_lock_key
                }),
            )?;
            tmp.as_file().sync_all()?;
            match tmp.persist_noclobber(path) {
                Ok(_) => (),
                Err(e) if e.error.kind() == ErrorKind::AlreadyExists => return identity(path),
                Err(e) => return Err(e.error.into()),
            }
        }
        Err(e) => return Err(e.into()),
    }
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn state_reuses_sdk_keys_and_preserves_existing_files() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("state");
        let created = identity(&path)?;
        assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o777, 0o600);
        let legacy = serde_json::to_vec(&serde_json::json!({
            "machineKey": created.machine_key, "nodeKey": created.node_key,
            "authorized": true, "homeDERP": 2
        }))?;
        fs::write(&path, &legacy)?;
        let loaded = identity(&path)?;
        assert_eq!(loaded.node_key.public_key(), created.node_key.public_key());
        assert_eq!(
            loaded.machine_key.public_key(),
            created.machine_key.public_key()
        );
        assert_eq!(fs::read(&path)?, legacy);
        fs::write(&path, b"invalid")?;
        assert!(identity(&path).is_err());
        assert_eq!(fs::read(path)?, b"invalid");
        Ok(())
    }
}
