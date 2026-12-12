// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use std::{collections::HashMap, net::SocketAddr, num::NonZeroU32, path::PathBuf};

pub(super) type WorkerCpus = HashMap<String, NonZeroU32>;
pub(super) type WorkerMemory = HashMap<String, HashMap<String, NonZeroU32>>;

use anyhow::{Context, Result, ensure};
use clap::{Args, ValueEnum};
use serde::Deserialize;
use tracing::level_filters::LevelFilter;
use url::Url;

#[derive(Args)]
pub struct Options {
    /// Read gateway settings from TOML. Explicit flags override the file.
    #[arg(long, value_name = "FILE")]
    config: Option<PathBuf>,
    #[command(flatten)]
    settings: Settings,
}

#[derive(Clone, Copy, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub(super) enum Guest {
    Alpine,
    #[serde(rename = "alpine-vm")]
    AlpineVm,
    #[serde(rename = "debian-vm")]
    DebianVm,
    #[serde(rename = "ubuntu-vm")]
    UbuntuVm,
    #[serde(rename = "claude-vm")]
    ClaudeVm,
    #[serde(rename = "codex-vm")]
    CodexVm,
    #[serde(rename = "arch-vm")]
    ArchVm,
    #[serde(rename = "nixos-vm")]
    NixosVm,
    #[serde(rename = "fedora-vm")]
    FedoraVm,
    #[serde(rename = "opensuse-vm")]
    OpensuseVm,
    #[serde(rename = "gentoo-vm")]
    GentooVm,
    #[serde(rename = "slackware-vm")]
    SlackwareVm,
    #[serde(rename = "freebsd-vm")]
    FreebsdVm,
    #[serde(rename = "netbsd-vm")]
    NetbsdVm,
    Debian,
    Nixos,
    Ubuntu,
    Fedora,
    Alma,
    Rocky,
    Arch,
    Gentoo,
    Opensuse,
    Slackware,
    Codex,
    Claude,
    Opencode,
    Kiro,
    Hermes,
    Openclaw,
    Freebsd,
    Netbsd,
    Openbsd,
    Zircon,
    Xnu,
    Basic,
    #[serde(rename = "standard-1")]
    #[value(name = "standard-1")]
    Standard1,
    #[serde(rename = "standard-2")]
    #[value(name = "standard-2")]
    Standard2,
    #[serde(rename = "gentoo-basic")]
    #[value(name = "gentoo-basic")]
    GentooBasic,
    #[serde(rename = "gentoo-1")]
    #[value(name = "gentoo-1")]
    Gentoo1,
    #[serde(rename = "gentoo-2")]
    #[value(name = "gentoo-2")]
    Gentoo2,
    #[serde(rename = "fedora-basic")]
    #[value(name = "fedora-basic")]
    FedoraBasic,
    #[serde(rename = "fedora-1")]
    #[value(name = "fedora-1")]
    Fedora1,
    #[serde(rename = "fedora-2")]
    #[value(name = "fedora-2")]
    Fedora2,
    #[serde(rename = "slackware-basic")]
    #[value(name = "slackware-basic")]
    SlackwareBasic,
    #[serde(rename = "slackware-1")]
    #[value(name = "slackware-1")]
    Slackware1,
    #[serde(rename = "slackware-2")]
    #[value(name = "slackware-2")]
    Slackware2,
    #[serde(rename = "nixos-basic")]
    #[value(name = "nixos-basic")]
    NixosBasic,
    #[serde(rename = "nixos-1")]
    #[value(name = "nixos-1")]
    Nixos1,
    #[serde(rename = "nixos-2")]
    #[value(name = "nixos-2")]
    Nixos2,
}

/// Containers on Cloudflare: profile, distribution, instance type and its
/// memory in MiB. Debian takes the instance type's name.
pub(super) const CONTAINER_PROFILES: &[(&str, &str, &str, u32)] = &[
    ("basic", "Debian trixie", "basic", 1024),
    ("gentoo-basic", "Gentoo", "basic", 1024),
    ("fedora-basic", "Fedora", "basic", 1024),
    ("slackware-basic", "Slackware", "basic", 1024),
    ("nixos-basic", "NixOS", "basic", 1024),
    ("standard-1", "Debian trixie", "standard-1", 4096),
    ("gentoo-1", "Gentoo", "standard-1", 4096),
    ("fedora-1", "Fedora", "standard-1", 4096),
    ("slackware-1", "Slackware", "standard-1", 4096),
    ("nixos-1", "NixOS", "standard-1", 4096),
    ("standard-2", "Debian trixie", "standard-2", 6144),
    ("gentoo-2", "Gentoo", "standard-2", 6144),
    ("fedora-2", "Fedora", "standard-2", 6144),
    ("slackware-2", "Slackware", "standard-2", 6144),
    ("nixos-2", "NixOS", "standard-2", 6144),
];

/// Profiles that exactly one pinned worker hosts and that only their SSH
/// username selects: bsdkrun VMs and Cloudflare containers.
pub(super) fn pinned_profile(name: &str) -> bool {
    name.ends_with("-vm") || CONTAINER_PROFILES.iter().any(|(profile, ..)| *profile == name)
}

#[derive(Args, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
struct Settings {
    /// SSH listen address (default 127.0.0.1:2222).
    #[arg(long)]
    listen: Option<SocketAddr>,
    /// Let supported SSH usernames select the guest OS; other names use the listener profile.
    #[arg(long, num_args=0..=1, require_equals=true, default_missing_value="true")]
    guest_username: Option<bool>,
    /// Additional per-OS SSH listeners, e.g. debian=127.0.0.1:2224 (repeatable).
    #[arg(long, value_name = "GUEST=ADDR")]
    guest_listen: Vec<String>,
    /// Allow a registered worker for an OS (repeat to allow additional workers).
    #[arg(long, value_name = "GUEST=WORKER_ID")]
    guest_worker: Vec<String>,
    /// CPU count for workers that serve a fixed SMP kernel configuration.
    #[arg(skip)]
    worker_cpus: WorkerCpus,
    /// Per-worker memory defaults by guest profile, configured in TOML.
    #[arg(skip)]
    worker_memory_mib: WorkerMemory,
    /// Machine API URL (default http://127.0.0.1:7781). Set UNKERNEL_API_TOKEN for authentication.
    #[arg(long)]
    api: Option<Url>,
    /// Bind the cluster coordinator HTTP listener on the private network.
    #[arg(long)]
    coordinator_listen: Option<SocketAddr>,
    /// Serve the cluster admin API and dashboard on a separate listen address.
    #[arg(long)]
    admin_listen: Option<SocketAddr>,
    /// Serve a Wisp relay (the browser page's guest network) on a separate listen address.
    #[arg(long)]
    wisp_listen: Option<SocketAddr>,
    /// Origin allowed to use the Wisp relay, e.g. https://ssh.example.com (repeatable; others get 404).
    #[arg(long, value_name = "ORIGIN")]
    wisp_origins: Vec<String>,
    /// Use an existing coordinator for SSH placement, events and admission.
    #[arg(long)]
    coordinator: Option<Url>,
    /// Persistent Ed25519 server key. Generated on first use.
    #[arg(long)]
    host_key: Option<PathBuf>,
    /// Local SQLite database for gateway events and rate limits.
    #[arg(long)]
    gateway_database: Option<PathBuf>,
    /// Concurrent unauthenticated connections across this gateway's SSH listeners (default 64).
    #[arg(long)]
    max_unauthenticated: Option<u32>,
    /// Seconds from TCP acceptance to successful SSH authentication (default 30).
    #[arg(long)]
    auth_timeout_seconds: Option<u32>,
    /// TCP admissions per minute per peer IP (default 60).
    #[arg(long)]
    connections_per_minute: Option<u32>,
    /// Interactive shell admissions per minute per verified public key (default 20).
    #[arg(long)]
    shells_per_minute: Option<u32>,
    /// Welcome notice shown once when a new guest shell opens.
    #[arg(long)]
    welcome_message: Option<String>,
    /// Message shown to SSH clients when worker capacity is exhausted.
    #[arg(long)]
    capacity_message: Option<String>,
    /// SSH disconnect message when the listener is full or admission is unavailable.
    #[arg(long)]
    unavailable_message: Option<String>,
    /// First-machine admissions per rolling hour across the cluster (default 10; zero pauses registration).
    #[arg(long)]
    new_machines_per_hour: Option<u32>,
    /// Maximum registered machine keys across the cluster (default 100).
    #[arg(long)]
    max_registered_machines: Option<u32>,
    /// Minimum stderr tracing level (default info).
    #[arg(long)]
    log_level: Option<String>,
    /// OS image for new keys (default alpine).
    #[arg(long, value_enum)]
    guest: Option<Guest>,
    /// Guest vCPUs (default 1).
    #[arg(long)]
    cpus: Option<u32>,
    /// Per-key guest RAM in MiB (defaults to the guest's boot profile).
    #[arg(long)]
    memory_mib: Option<u32>,
    /// Running-time allowance in seconds per UTC day (default 3600).
    #[arg(long)]
    daily_seconds: Option<u32>,
    /// Enable user-mode networking in new guests (default false).
    #[arg(long, num_args=0..=1, require_equals=true, default_missing_value="true")]
    network: Option<bool>,
    /// Linux writable disk template on the API host (default vendor/build/disk/kwdata.kwsparse.gz).
    #[arg(long)]
    data_template: Option<PathBuf>,
}

pub(super) struct Gateway {
    pub worker_cpus: WorkerCpus,
    pub worker_memory_mib: WorkerMemory,
    pub guest_username: bool,
    pub admin_listen: Option<SocketAddr>,
    pub wisp_listen: Option<SocketAddr>,
    pub wisp_origins: Vec<String>,
    pub guest_workers: std::collections::HashMap<String, std::collections::HashSet<String>>,
    pub guest_listen: Vec<(String, SocketAddr)>,
    pub coordinator_listen: Option<SocketAddr>,
    pub coordinator: Option<Url>,
    pub listen: SocketAddr,
    pub api: Url,
    pub host_key: Option<PathBuf>,
    pub gateway_database: Option<PathBuf>,
    pub max_unauthenticated: u32,
    pub auth_timeout_seconds: u32,
    pub welcome_message: Option<String>,
    pub unavailable_message: Option<String>,
    pub capacity_message: Option<String>,
    pub connections_per_minute: u32,
    pub shells_per_minute: u32,
    pub new_machines_per_hour: u32,
    pub max_registered_machines: u32,
    pub log_level: LevelFilter,
    pub guest: String,
    pub cpus: u32,
    pub memory_mib: Option<u32>,
    pub daily_seconds: u32,
    pub network: bool,
    pub data_template: PathBuf,
}

fn validate_identity(identity: &str) -> Result<()> {
    ensure!(
        identity.len() == 32
            && identity
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        "invalid worker identity"
    );
    Ok(())
}

impl Settings {
    fn validate(&self) -> Result<()> {
        for (name, value, max) in [
            ("max-unauthenticated", self.max_unauthenticated, 65535),
            ("auth-timeout-seconds", self.auth_timeout_seconds, 3600),
            ("cpus", self.cpus, 256),
            ("connections-per-minute", self.connections_per_minute, 60000),
            ("shells-per-minute", self.shells_per_minute, 60000),
            ("daily-seconds", self.daily_seconds, 86400),
            ("memory-mib", self.memory_mib, u32::MAX),
        ] {
            if let Some(n) = value {
                ensure!((1..=max).contains(&n), "{name} must be between 1 and {max}");
            }
        }
        for (name, message) in [
            ("welcome-message", &self.welcome_message),
            ("capacity-message", &self.capacity_message),
            ("unavailable-message", &self.unavailable_message),
        ] {
            let Some(message) = message else { continue };
            ensure!(
                !message.trim().is_empty()
                    && message.len() <= 1024
                    && !message.chars().any(char::is_control),
                "{name} must be a nonempty single line of at most 1024 bytes without control characters"
            );
        }
        if let Some(level) = &self.log_level {
            level.parse::<LevelFilter>().context("invalid log-level")?;
        }
        for origin in &self.wisp_origins {
            super::wisp::origin(origin).with_context(|| format!("invalid wisp-origins entry {origin}"))?;
        }
        if let Some(api) = &self.api {
            ensure!(
                matches!(api.scheme(), "http" | "https"),
                "expected an HTTP(S) machine API"
            );
        }
        Ok(())
    }
}

impl Options {
    pub(super) fn from_file(config: Option<PathBuf>) -> Self {
        Self {
            config,
            settings: Settings::default(),
        }
    }
    pub(super) fn resolve(self) -> Result<Gateway> {
        let cli = self.settings;
        cli.validate()?;
        let mut file = Settings::default();
        if let Some(path) = self.config {
            let input = std::fs::read_to_string(&path)
                .with_context(|| format!("read SSH gateway config {}", path.display()))?;
            file = toml::from_str(&input)
                .with_context(|| format!("parse SSH gateway config {}", path.display()))?;
            file.validate()
                .with_context(|| format!("invalid SSH gateway config {}", path.display()))?;
            if let Some(dir) = path.parent() {
                for value in [&mut file.host_key, &mut file.gateway_database]
                    .into_iter()
                    .flatten()
                {
                    *value = dir.join(&*value);
                }
            }
        }
        let coordinator = cli.coordinator.or(file.coordinator);
        let coordinator_listen = cli.coordinator_listen.or(file.coordinator_listen);
        ensure!(
            coordinator.is_none() || coordinator_listen.is_none(),
            "choose either coordinator or coordinator-listen"
        );
        let admin_listen = cli.admin_listen.or(file.admin_listen);
        ensure!(
            admin_listen.is_none() || coordinator.is_none(),
            "run the admin listener on the coordinator host"
        );
        let wisp_listen = cli.wisp_listen.or(file.wisp_listen);
        let wisp_origins = if cli.wisp_origins.is_empty() {
            file.wisp_origins
        } else {
            cli.wisp_origins
        }
        .iter()
        .map(|origin| super::wisp::origin(origin))
        .collect::<Result<Vec<_>>>()?;
        ensure!(
            wisp_listen.is_none() || !wisp_origins.is_empty(),
            "wisp-listen needs at least one wisp-origins entry"
        );
        let guest_username = cli.guest_username.or(file.guest_username).unwrap_or(false);
        ensure!(
            !guest_username || coordinator.is_none(),
            "configure guest-username on the coordinator host"
        );
        let listeners = if cli.guest_listen.is_empty() {
            file.guest_listen
        } else {
            cli.guest_listen
        };
        let mut guest_listen = Vec::new();
        for listener in listeners {
            let (guest, address) = listener
                .split_once('=')
                .context("expected GUEST=ADDR in guest-listen")?;
            Guest::from_str(guest, false).map_err(anyhow::Error::msg)?;
            guest_listen.push((guest.to_owned(), address.parse()?));
        }
        ensure!(
            guest_listen.is_empty() || coordinator.is_none(),
            "configure guest-listen on the coordinator host"
        );
        let pins = if cli.guest_worker.is_empty() {
            file.guest_worker
        } else {
            cli.guest_worker
        };
        ensure!(
            pins.is_empty() || coordinator.is_none(),
            "configure guest-worker on the coordinator host"
        );
        let mut guest_workers = std::collections::HashMap::new();
        for pin in pins {
            let (guest, identity) = pin
                .split_once('=')
                .context("expected GUEST=WORKER_ID in guest-worker")?;
            Guest::from_str(guest, false).map_err(anyhow::Error::msg)?;
            validate_identity(identity)?;
            ensure!(
                guest_workers
                    .entry(guest.to_owned())
                    .or_insert_with(std::collections::HashSet::new)
                    .insert(identity.to_owned()),
                "duplicate worker pin for {guest}={identity}"
            );
        }
        ensure!(
            file.worker_memory_mib.is_empty() || coordinator.is_none(),
            "configure worker-memory-mib on the coordinator host"
        );
        ensure!(
            file.worker_cpus.is_empty() || coordinator.is_none(),
            "configure worker-cpus on the coordinator host"
        );
        for (identity, cpus) in &file.worker_cpus {
            validate_identity(identity)?;
            ensure!(cpus.get() <= 64, "worker-cpus exceeds 64 CPUs");
        }
        for (identity, guests) in &file.worker_memory_mib {
            validate_identity(identity)?;
            for guest in guests.keys() {
                Guest::from_str(guest, false).map_err(anyhow::Error::msg)?;
            }
        }
        let guest = cli.guest.or(file.guest).unwrap_or(Guest::Alpine);
        let mut vm_worker = None;
        for (name, pins) in guest_workers.iter().filter(|(name, _)| pinned_profile(name)) {
            ensure!(pins.len() == 1, "{name} requires exactly one pinned worker");
            let worker = pins.iter().next().unwrap();
            if name.ends_with("-vm") {
                ensure!(vm_worker.is_none_or(|id| id == worker), "VM profiles must share one worker");
                vm_worker = Some(worker);
            }
        }
        ensure!(
            !pinned_profile(guest.to_possible_value().unwrap().get_name())
                && !guest_listen.iter().any(|(guest, _)| pinned_profile(guest)),
            "VM and container profiles require their explicit SSH username"
        );
        Ok(Gateway {
            worker_cpus: file.worker_cpus,
            worker_memory_mib: file.worker_memory_mib,
            guest_username,
            guest_workers,
            guest_listen,
            admin_listen,
            wisp_listen,
            wisp_origins,
            coordinator,
            coordinator_listen,
            listen: cli
                .listen
                .or(file.listen)
                .unwrap_or(([127, 0, 0, 1], 2222).into()),
            api: cli
                .api
                .or(file.api)
                .unwrap_or_else(|| Url::parse("http://127.0.0.1:7781").unwrap()),
            host_key: cli.host_key.or(file.host_key),
            gateway_database: cli.gateway_database.or(file.gateway_database),
            max_unauthenticated: cli
                .max_unauthenticated
                .or(file.max_unauthenticated)
                .unwrap_or(64),
            auth_timeout_seconds: cli
                .auth_timeout_seconds
                .or(file.auth_timeout_seconds)
                .unwrap_or(30),
            welcome_message: cli.welcome_message.or(file.welcome_message),
            unavailable_message: cli.unavailable_message.or(file.unavailable_message),
            capacity_message: cli.capacity_message.or(file.capacity_message),
            connections_per_minute: cli
                .connections_per_minute
                .or(file.connections_per_minute)
                .unwrap_or(60),
            shells_per_minute: cli
                .shells_per_minute
                .or(file.shells_per_minute)
                .unwrap_or(20),
            new_machines_per_hour: cli
                .new_machines_per_hour
                .or(file.new_machines_per_hour)
                .unwrap_or(10),
            max_registered_machines: cli
                .max_registered_machines
                .or(file.max_registered_machines)
                .unwrap_or(100),
            log_level: cli
                .log_level
                .or(file.log_level)
                .as_deref()
                .unwrap_or("info")
                .parse()?,
            guest: guest.to_possible_value().unwrap().get_name().to_owned(),
            cpus: cli.cpus.or(file.cpus).unwrap_or(1),
            memory_mib: cli.memory_mib.or(file.memory_mib),
            daily_seconds: cli.daily_seconds.or(file.daily_seconds).unwrap_or(3600),
            network: cli.network.or(file.network).unwrap_or(false),
            data_template: cli
                .data_template
                .or(file.data_template)
                .unwrap_or_else(|| "vendor/build/disk/kwdata.kwsparse.gz".into()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        opts: Options,
    }

    #[test]
    fn file_and_explicit_flags() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gateway.toml");
        std::fs::write(
            &path,
            "cpus=4\nnetwork=true\nhost-key='host'\ndata-template='api.img'",
        )
        .unwrap();
        let load = |args: &[&str]| {
            Cli::parse_from(
                ["ssh-server", "--config", path.to_str().unwrap()]
                    .into_iter()
                    .chain(args.iter().copied()),
            )
            .opts
            .resolve()
            .unwrap()
        };
        assert!(load(&[]).network);
        let config = load(&["--cpus", "1", "--network=false"]);
        assert!(!config.network);
        assert_eq!(config.cpus, 1);
        assert_eq!(config.host_key.unwrap(), dir.path().join("host"));
        assert_eq!(config.data_template, PathBuf::from("api.img"));
        assert!(
            Cli::parse_from(["ssh-server", "--network"])
                .opts
                .resolve()
                .unwrap()
                .network
        );
    }

    #[test]
    fn pinned_container_profiles() {
        let resolve = |args: &[&str]| {
            Cli::try_parse_from(["ssh-server"].into_iter().chain(args.iter().copied()))
                .map_err(anyhow::Error::from)
                .and_then(|cli| cli.opts.resolve())
        };
        let a = "0123456789abcdef0123456789abcdef";
        let b = "fedcba9876543210fedcba9876543210";
        let config = resolve(&["--guest-worker", &format!("standard-1={a}"),
            "--guest-worker", &format!("standard-2={b}"), "--guest-worker", &format!("netbsd-vm={a}")]).unwrap();
        assert_eq!(config.guest_workers["standard-1"].len(), 1);
        assert!(resolve(&["--guest-worker", &format!("basic={a}"), "--guest-worker", &format!("basic={b}")]).is_err());
        assert!(resolve(&["--guest", "basic"]).is_err());
        assert!(resolve(&["--guest-listen", "standard-2=127.0.0.1:2224"]).is_err());
    }

    #[test]
    fn validate_file_settings() {
        let load = |input: &str| -> Result<()> {
            let settings: Settings = toml::from_str(input)?;
            settings.validate()
        };
        load(include_str!("../../../examples/ssh-gateway.toml")).unwrap();
        for input in [
            "unknown=true",
            "max-unauthenticated=0",
            "auth-timeout-seconds=0",
            "cpus=0",
            "network='true'",
            "log-level='loud'",
            "guest='other'",
            "listen=[",
            "wisp-origins=['ssh.example.com']",
        ] {
            assert!(load(input).is_err(), "{input}");
        }
    }

    #[test]
    fn wisp_listener_needs_origins() {
        let resolve = |args: &[&str]| {
            Cli::try_parse_from(["ssh-server"].into_iter().chain(args.iter().copied()))
                .map_err(anyhow::Error::from)
                .and_then(|cli| cli.opts.resolve())
        };
        assert!(resolve(&["--wisp-listen", "127.0.0.1:6680"]).is_err());
        let config = resolve(&[
            "--wisp-listen", "127.0.0.1:6680",
            "--wisp-origins", "https://ssh.example.com/",
            "--wisp-origins", "http://localhost:5173",
        ])
        .unwrap();
        assert_eq!(config.wisp_listen, Some(([127, 0, 0, 1], 6680).into()));
        assert_eq!(config.wisp_origins, ["https://ssh.example.com", "http://localhost:5173"]);
    }
}
