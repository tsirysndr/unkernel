// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
mod terminal;

use anyhow::{Context, Result, ensure};
use russh::{
    Channel, ChannelId, MethodKind,
    keys::{Algorithm, HashAlg, PrivateKey, ssh_key::LineEnding},
    server::{self, Msg, Server as _, Session},
};
use std::{
    net::SocketAddr,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

#[derive(clap::Args)]
pub struct Options {
    /// SSH listen address.
    #[arg(long, default_value = "127.0.0.1:2222")]
    listen: SocketAddr,
    /// Machine API URL. Supply its bearer token in UNKERNEL_API_TOKEN.
    #[arg(long, default_value = "http://127.0.0.1:7781")]
    api: url::Url,
    /// Persistent Ed25519 server key. Generated on first use.
    #[arg(long)]
    host_key: Option<PathBuf>,
    /// OS image for new keys.
    #[arg(long, default_value="alpine",value_parser=["alpine","debian","freebsd","netbsd","openbsd","xnu"])]
    guest: String,
    #[arg(long,default_value_t=1,value_parser=clap::value_parser!(u32).range(1..=256))]
    cpus: u32,
    /// Per-key guest RAM in MiB (defaults to the guest's boot profile).
    #[arg(long,value_parser=clap::value_parser!(u32).range(1..))]
    memory_mib: Option<u32>,
    /// Per-key running-time allowance in seconds per UTC day.
    #[arg(long,default_value_t=3600,value_parser=clap::value_parser!(u32).range(1..=86400))]
    daily_seconds: u32,
    /// Enable user-mode networking in newly provisioned guests.
    #[arg(long)]
    network: bool,
    /// Linux writable disk template on the API host. Its size sets the disk quota.
    #[arg(long, default_value = "vendor/build/disk/kwdata.kwsparse.gz")]
    data_template: PathBuf,
}
struct Backend {
    api: url::Url,
    token: String,
    quota: serde_json::Value,
    http: ureq::Agent,
}
fn host_key(path: &Path) -> Result<PrivateKey> {
    if path.exists() {
        ensure!(
            std::fs::metadata(path)?.permissions().mode() & 0o077 == 0,
            "SSH host key must be owner-only"
        );
        return Ok(PrivateKey::read_openssh_file(path)?);
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)?;
    let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    key.write_openssh(tmp.as_file_mut(), LineEnding::LF)?;
    tmp.as_file().sync_all()?;
    match tmp.persist_noclobber(path) {
        Ok(_) => Ok(key),
        Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => host_key(path),
        Err(e) => Err(e.into()),
    }
}
pub async fn serve(o: Options) -> Result<()> {
    let path = match o.host_key {
        Some(p) => p,
        None => {
            let dir = std::env::var_os("XDG_STATE_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/state")))
                .context("set --host-key")?;
            dir.join("unkernel/ssh_host_ed25519_key")
        }
    };
    ensure!(
        matches!(o.api.scheme(), "http" | "https"),
        "expected an HTTP(S) machine API"
    );
    let token = std::env::var("UNKERNEL_API_TOKEN")
        .context("set UNKERNEL_API_TOKEN to the machine API token")?;
    let config = Arc::new(server::Config {
        methods: (&[MethodKind::PublicKey][..]).into(),
        keys: vec![host_key(&path)?],
        inactivity_timeout: Some(Duration::from_secs(600)),
        ..Default::default()
    });
    let memory_mib = o.memory_mib.unwrap_or(match o.guest.as_str() {
        "freebsd" | "openbsd" => 1024,
        "xnu" => 2048,
        _ => 256,
    });
    let backend = Arc::new(Backend {
        api: o.api,
        token,
        quota: serde_json::json!({
            "guest": o.guest,
            "cpus": o.cpus,
            "memory_mib": memory_mib,
            "daily_seconds": o.daily_seconds,
            "template": o.data_template,
            "network": o.network,
        }),
        http: ureq::Agent::config_builder()
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(60)))
            .http_status_as_error(false)
            .build()
            .new_agent(),
    });
    let listener = tokio::net::TcpListener::bind(o.listen).await?;
    eprintln!("SSH listening on {}", listener.local_addr()?);
    Gateway(backend).run_on_socket(config, &listener).await?;
    Ok(())
}
struct Gateway(Arc<Backend>);
impl server::Server for Gateway {
    type Handler = Client;
    fn new_client(&mut self, _: Option<SocketAddr>) -> Client {
        Client {
            backend: self.0.clone(),
            key: None,
            channel: None,
            task: None,
            size: (24, 80),
        }
    }
}
struct Client {
    backend: Arc<Backend>,
    key: Option<String>,
    channel: Option<Channel<Msg>>,
    task: Option<tokio::task::JoinHandle<()>>,
    size: (u16, u16),
}
impl Drop for Client {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}
impl server::Handler for Client {
    type Error = anyhow::Error;
    async fn auth_publickey(
        &mut self,
        _: &str,
        key: server::VerifiedPublicKey<'_>,
    ) -> Result<server::Auth> {
        let fp = key.public_key.fingerprint(HashAlg::Sha256);
        self.key = Some(fp.as_bytes().iter().map(|b| format!("{b:02x}")).collect());
        Ok(server::Auth::Accept)
    }
    async fn channel_open_session(
        &mut self,
        ch: Channel<Msg>,
        reply: server::ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<()> {
        if self.channel.is_none() && self.task.is_none() && self.key.is_some() {
            self.channel = Some(ch);
            reply.accept().await;
        }
        Ok(())
    }
    async fn pty_request(
        &mut self,
        id: ChannelId,
        _: &str,
        w: u32,
        h: u32,
        _: u32,
        _: u32,
        _: &[(russh::Pty, u32)],
        s: &mut Session,
    ) -> Result<()> {
        self.size = terminal::size(w, h);
        s.channel_success(id)?;
        Ok(())
    }
    async fn shell_request(&mut self, id: ChannelId, s: &mut Session) -> Result<()> {
        let Some(mut ch) = self.channel.take() else {
            s.channel_failure(id)?;
            return Ok(());
        };
        let key = self.key.clone().context("missing authenticated key")?;
        let backend = self.backend.clone();
        let size = self.size;
        s.channel_success(id)?;
        self.task = Some(tokio::spawn(async move {
            let code = match terminal::run(&mut ch, backend, key, size).await {
                Ok(()) => 0,
                Err(e) => {
                    let _ = ch
                        .data_bytes(format!("unkernel: {e}\r\n").into_bytes())
                        .await;
                    1
                }
            };
            let _ = ch.exit_status(code).await;
            let _ = ch.eof().await;
            let _ = ch.close().await;
        }));
        Ok(())
    }
    async fn channel_close(&mut self, _: ChannelId, _: &mut Session) -> Result<()> {
        self.channel = None;
        if let Some(task) = self.task.take() {
            task.abort();
        }
        Ok(())
    }
    async fn env_request(
        &mut self,
        id: ChannelId,
        _: &str,
        _: &str,
        s: &mut Session,
    ) -> Result<()> {
        s.channel_failure(id)?;
        Ok(())
    }
    async fn exec_request(&mut self, id: ChannelId, _: &[u8], s: &mut Session) -> Result<()> {
        s.channel_failure(id)?;
        Ok(())
    }
    async fn subsystem_request(&mut self, id: ChannelId, _: &str, s: &mut Session) -> Result<()> {
        s.channel_failure(id)?;
        Ok(())
    }
}
