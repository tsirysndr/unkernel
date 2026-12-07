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

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Enrollment {
    server: String,
    hostname: String,
    auth_key: String,
    machine_key: String,
    node_key: String,
}

/// The worker supplies the SSH account and instance. The broker derives the
/// owning fingerprint from the gateway database and returns host-only keys.
pub(crate) async fn sandbox(account: &str) -> Result<super::user::overlay::Overlay> {
    let instance = std::env::var("UNKERNEL_SANDBOX_INSTANCE")?;
    ensure!(
        [account, &instance]
            .iter()
            .all(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit())),
        "invalid sandbox enrollment identity"
    );
    let broker = std::env::var("UNKERNEL_SSH_TAILNET_BROKER")?;
    let output = tokio::time::timeout(
        Duration::from_secs(40),
        tokio::process::Command::new("ssh")
            .args([
                "-T",
                "-oBatchMode=yes",
                "-oStrictHostKeyChecking=yes",
                "-oConnectTimeout=8",
                "--",
                &broker,
                "enroll",
                account,
                &instance,
            ])
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await??;
    ensure!(output.status.success(), "sandbox network enrollment failed");
    let data: Enrollment =
        serde_json::from_slice(&output.stdout).context("invalid sandbox enrollment response")?;
    enrolled_overlay(data).await
}

async fn enrolled_overlay(data: Enrollment) -> Result<super::user::overlay::Overlay> {
    let mut config = tailscale::Config {
        requested_hostname: Some(data.hostname),
        control_server_url: data.server.parse()?,
        ephemeral: false,
        reauth_on_expiry: false,
        ..Default::default()
    };
    config.allow_http_key_fetch = config.control_server_url.scheme() == "http";
    config.key_state.machine_key = data.machine_key.parse()?;
    config.key_state.node_key = data.node_key.parse()?;
    let mut overlay = super::user::overlay::Overlay::new(config, Some(data.auth_key)).await?;
    overlay.isolate_sandbox()?;
    Ok(overlay)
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

#[cfg(test)]
mod enrollment_checks {
    use super::*;
    use crate::user::overlay::Overlay;
    use etherparse::PacketBuilder;
    use hickory_proto::{
        op::{Message, Query, ResponseCode},
        rr::{Name, RecordType},
    };
    use std::{net::Ipv4Addr, sync::Arc};
    use tokio::{sync::mpsc, task::JoinSet, time::timeout};

    async fn address(node: &Overlay, name: &str) -> Result<Option<Ipv4Addr>> {
        let mut request = Message::new();
        request.add_query(Query::query(Name::from_ascii(name)?, RecordType::A));
        let answer = Message::from_vec(
            &node
                .dns(&request.to_vec()?)
                .await?
                .context("no local DNS response")?,
        )?;
        if let Some(ip) = answer
            .answers()
            .first()
            .and_then(|r| r.data())
            .and_then(|d| d.as_a())
        {
            return Ok(Some(ip.0));
        }
        ensure!(
            matches!(
                answer.response_code(),
                ResponseCode::NXDomain | ResponseCode::ServFail
            ),
            "unexpected DNS answer"
        );
        Ok(None)
    }

    fn echo(target: Ipv4Addr, reply: bool) -> Result<Vec<u8>> {
        let ip = PacketBuilder::ethernet2([0; 6], [0; 6]).ipv4([10, 0, 2, 15], target.octets(), 64);
        let icmp = if reply {
            ip.icmpv4_echo_reply(7, 9)
        } else {
            ip.icmpv4_echo_request(7, 9)
        };
        let mut packet = Vec::new();
        icmp.write(&mut packet, b"unkernel network probe")?;
        Ok(packet)
    }

    // Credentials are single-use test enrollments for two nodes under one
    // owner followed by one under a different owner, on a dedicated controller.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "requires three real Headscale enrollment responses"]
    async fn owner_isolation() -> Result<()> {
        let data: Vec<Enrollment> =
            serde_json::from_slice(&fs::read(std::env::var("UNKERNEL_TEST_ENROLLMENTS")?)?)?;
        ensure!(data.len() == 3, "need three nodes");
        let names: Vec<_> = data.iter().map(|n| n.hostname.clone()).collect();
        let mut services = JoinSet::new();
        let mut nodes = Vec::new();
        let mut inputs = Vec::new();
        for config in data {
            let node = Arc::new(enrolled_overlay(config).await?);
            let (tx, rx) = mpsc::channel(16);
            node.start(&mut services, tx);
            nodes.push(node);
            inputs.push(rx);
        }
        let mut ips = Vec::new();
        for (i, name) in names.iter().enumerate() {
            let ip = timeout(Duration::from_secs(60), async {
                loop {
                    if let Some(ip) = address(&nodes[i], name).await? {
                        return Ok::<_, anyhow::Error>(ip);
                    }
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
            })
            .await
            .context("sandbox registration did not become ready")??;
            ips.push(ip);
        }
        ensure!(
            address(&nodes[0], &names[1]).await? == Some(ips[1]),
            "sibling DNS missing"
        );
        for (a, b) in [(0, 2), (2, 0)] {
            ensure!(
                address(&nodes[a], &names[b]).await?.is_none(),
                "other owner's name visible"
            );
            let _ = nodes[a].outbound(&echo(ips[b], false)?).await;
            ensure!(
                timeout(Duration::from_secs(2), inputs[b].recv())
                    .await
                    .is_err(),
                "other owner's packet delivered"
            );
        }
        for attempt in 0..12 {
            nodes[0].outbound(&echo(ips[1], false)?).await?;
            if let Ok(Some(packet)) = timeout(Duration::from_secs(2), inputs[1].recv()).await {
                ensure!(
                    packet.get(34) == Some(&8) && packet[26..30] == ips[0].octets(),
                    "invalid echo request"
                );
                nodes[1].outbound(&echo(ips[0], true)?).await?;
                let reply = timeout(Duration::from_secs(5), inputs[0].recv())
                    .await?
                    .context("closed")?;
                ensure!(
                    reply.get(34) == Some(&0) && reply[26..30] == ips[1].octets(),
                    "invalid echo reply"
                );
                return Ok(());
            }
            ensure!(attempt < 11, "sibling echo timed out");
        }
        unreachable!()
    }
}
