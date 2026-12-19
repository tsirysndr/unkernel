// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use crate::{Error, Spec, worker};
use anyhow::{Context, Result, ensure};
use sqlx::{
    Row, SqlitePool,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};
use std::{
    collections::{BTreeMap, VecDeque},
    fs::{File, OpenOptions},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
};
use tokio::{
    io::AsyncReadExt,
    process::{Child, Command},
    sync::mpsc,
};

pub(crate) type Validator = fn(Vec<String>) -> Result<Option<PathBuf>, String>;
#[derive(Default)]
pub(crate) struct Output {
    pub run: u64,
    pub end: u64,
    pub bytes: VecDeque<u8>,
}
impl Output {
    pub fn read_since(&self, run: Option<u64>, offset: Option<u64>) -> (u64, Vec<u8>) {
        let first = self.end - self.bytes.len() as u64;
        let start = if run == Some(self.run) {
            offset
                .filter(|&at| at <= self.end)
                .unwrap_or(first)
                .max(first)
        } else {
            first
        };
        let bytes = self
            .bytes
            .range((start - first) as usize..)
            .copied()
            .collect::<Vec<_>>();
        (start, bytes)
    }
}
pub(crate) type Log = Arc<Mutex<Output>>;
pub(crate) struct Live {
    pub monitor: Option<crate::monitor::Feed>,
    pub access: Arc<Access>,
    pub sockets: tempfile::TempDir,
    pub child: Child,
    pub control: mpsc::Sender<worker::Request>,
    pub drain: tokio::task::JoinHandle<()>,
}

/// Each live run owns its timer. Worker shutdown also stops its guest processes.
pub(crate) struct Access {
    activity: Mutex<Activity>,
}

struct Activity {
    last_access: std::time::Instant,
    terminals: usize,
}

impl Access {
    fn new() -> Self {
        Self {
            activity: Mutex::new(Activity {
                last_access: std::time::Instant::now(),
                terminals: 0,
            }),
        }
    }

    pub fn touch(&self) {
        self.activity.lock().unwrap().last_access = std::time::Instant::now();
    }

    pub fn terminal(self: &Arc<Self>) -> TerminalLease {
        self.activity.lock().unwrap().terminals += 1;
        TerminalLease(self.clone())
    }

    fn expired(&self) -> bool {
        let activity = self.activity.lock().unwrap();
        activity.terminals == 0
            && activity.last_access.elapsed() >= std::time::Duration::from_secs(48 * 3600)
    }
}

pub(crate) struct TerminalLease(Arc<Access>);

impl Drop for TerminalLease {
    fn drop(&mut self) {
        let mut access = self.0.activity.lock().unwrap();
        access.last_access = std::time::Instant::now();
        access.terminals -= 1;
    }
}

#[derive(serde::Serialize, Clone)]
pub(crate) struct Status {
    pub name: String,
    pub id: String,
    pub metadata: Option<crate::GuestMetadata>,
    pub parent_id: Option<String>,
    pub can_branch: bool,
    pub can_open_shell: bool,
    pub command: String,
    pub state: String,
    pub exit_code: Option<u8>,
}

pub(crate) enum BranchSource {
    Live(PathBuf),
    Checkpoint(PathBuf),
}

pub(crate) struct Machine {
    row_id: i64,
    pub(crate) ssh_account: bool,
    next_charge: Option<tokio::time::Instant>,
    checkpoint: Option<String>,
    pub status: Status,
    pub spec: Spec,
    pub live: Option<Live>,
    pub log: Log,
    pub log_changed: tokio::sync::watch::Sender<()>,
    pub restart: bool,
}

impl Machine {
    pub fn branch_source(&self) -> Option<BranchSource> {
        match self.status.state.as_str() {
            "running" => {
                let socket = self.live.as_ref()?.sockets.path().join("branch.sock");
                socket.exists().then_some(BranchSource::Live(socket))
            }
            "created" if matches!(self.spec.command.as_str(), "boot" | "run") => {
                let checkpoint = self.checkpoint.as_deref()?;
                let mut args = self
                    .spec
                    .args
                    .iter()
                    .map(String::as_str)
                    .take_while(|arg| *arg != "--");
                let mut uses_checkpoint = false;
                while let Some(arg) = args.next() {
                    if arg == "--restore" {
                        uses_checkpoint = args.next() == Some(checkpoint);
                        break;
                    }
                    if let Some(path) = arg.strip_prefix("--restore=") {
                        uses_checkpoint = path == checkpoint;
                        break;
                    }
                }
                let path = PathBuf::from(checkpoint);
                (uses_checkpoint && path.is_file()).then_some(BranchSource::Checkpoint(path))
            }
            _ => None,
        }
    }
    pub fn status(&self) -> Status {
        let mut status = self.status.clone();
        status.can_branch = self.branch_source().is_some();
        status.can_open_shell = status.state == "running"
            && self.live.as_ref().is_some_and(|l| {
                l.sockets.path().join("tty.sock").exists()
                    || l.sockets.path().join("bsdkrun-agent").is_file()
                    || status.metadata.as_ref().and_then(|m| m.os) == Some("Zircon")
            });
        status
    }

    pub async fn record(&mut self, db: &SqlitePool, state: &str, code: Option<u8>) -> Result<()> {
        sqlx::query("UPDATE machines SET state=?, exit_code=? WHERE id=?")
            .bind(state)
            .bind(code.map(i64::from))
            .bind(self.row_id)
            .execute(db)
            .await?;
        self.status.state = state.into();
        self.status.exit_code = code;
        Ok(())
    }

    fn spawn(&mut self, locks: &Path, network_owner: Option<&str>) -> Result<()> {
        let sockets = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()?;
        let mut worker = Command::new(std::env::current_exe()?);
        worker.arg("api-worker").arg("--lock").arg(locks.join(self.row_id.to_string()));
        if self.spec.args.first().is_some_and(|arg| arg.starts_with("bsdkrun:")) {
            worker.env("UNKERNEL_VOLUME_INSTANCE",&self.status.id);
            worker.arg("--bsdkrun-state").arg(locks.join("bsdkrun"));
        }
        worker.arg("--")
            .args(self.spec.argv())
            .current_dir(self.spec.cwd.as_deref().unwrap_or(Path::new(".")))
            .process_group(0)
            .env_remove("UNKERNEL_API_TOKEN")
            .env(
                "UNKERNEL_API_CONSOLE_SOCKET",
                sockets.path().join("tty.sock"),
            )
            .env(
                "UNKERNEL_API_BRANCH_SOCKET",
                sockets.path().join("branch.sock"),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        worker.env_remove("UNKERNEL_SANDBOX_ACCOUNT").env_remove("UNKERNEL_SANDBOX_INSTANCE");
        if let Some(owner) = network_owner {
            worker.env("UNKERNEL_SANDBOX_ACCOUNT", owner)
                .env("UNKERNEL_SANDBOX_INSTANCE", &self.status.id)
                .env("UNKERNEL_SANDBOX_NETWORK_STATUS", sockets.path().join("network.json"));
        }
        if self.ssh_account && self.spec.command == "boot"
            && self.spec.args.iter().any(|arg| arg == "--persist-disks")
            && !self.spec.args.iter().any(|arg| arg == "--os=zircon" || arg == "--jit")
        {
            worker.env("UNKERNEL_SSH_BRANCHABLE", "1");
            if let Some(checkpoint) = &self.checkpoint && Path::new(checkpoint).try_exists()? {
                worker.env("UNKERNEL_SSH_RESUME", checkpoint);
            }
        }
        let run = getrandom::u64()?;
        let mut child = worker.spawn()?;
        let mut output = child.stderr.take().unwrap();
        let control = worker::control(child.stdin.take().unwrap(), child.stdout.take().unwrap());
        self.log = Arc::new(Mutex::new(Output {
            run,
            ..Default::default()
        }));
        self.log_changed.send_replace(());
        let changed = self.log_changed.clone();
        let log = self.log.clone();
        let drain = tokio::spawn(async move {
            let mut buf = [0; 8192];
            while let Ok(n) = output.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                let mut log = log.lock().unwrap();
                let discard = (log.bytes.len() + n).saturating_sub(256 * 1024);
                log.bytes.drain(..discard);
                log.bytes.extend(&buf[..n]);
                log.end += n as u64;
                drop(log);
                changed.send_replace(());
            }
        });
        self.live = Some(Live {
            monitor: None,
            access: Arc::new(Access::new()),
            sockets,
            child,
            control,
            drain,
        });
        Ok(())
    }

    pub async fn start(&mut self, db: &SqlitePool, locks: &Path) -> Result<(), Error> {
        if self.live.is_some() {
            return Err(Error::conflict("machine is already active"));
        }
        if self.spec.args.first().is_some_and(|arg| arg.starts_with("bsdkrun:")) {
            let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true)
                .open(locks.join(self.row_id.to_string())).map_err(anyhow::Error::from)?;
            lock.try_lock().map_err(|_| Error::conflict("sandbox disk is busy"))?;
        }
        if self.ssh_account {
            crate::relocation::editable(db, self.row_id).await?;
            crate::ssh::charge(db, self.row_id, 1).await?;
            self.next_charge =
                Some(tokio::time::Instant::now() + std::time::Duration::from_secs(1));
        }
        let network_owner: Option<String> = if self.ssh_account
            && std::env::var_os("UNKERNEL_SSH_TAILNET_BROKER").is_some()
            && self.spec.args.iter().any(|arg| arg == "--net=user" || arg.starts_with("bsdkrun:"))
        {
            Some(sqlx::query_scalar("SELECT fingerprint FROM ssh_accounts WHERE machine_id=?")
                .bind(self.row_id).fetch_one(db).await.map_err(anyhow::Error::from)?)
        } else {
            None
        };
        self.record(db, "running", None).await?;
        if let Err(e) = self.spawn(locks, network_owner.as_deref()) {
            self.record(db, "exited", Some(1)).await?;
            return Err(e.into());
        }
        Ok(())
    }

    pub async fn refresh(&mut self, db: &SqlitePool, locks: &Path) -> Result<()> {
        let Some(live) = &mut self.live else {
            return Ok(());
        };
        if let Some(status) = live.child.try_wait()?
            && live.drain.is_finished()
        {
            self.record(db, "exited", Some(worker::code(status)))
                .await?;
            self.live = None;
            if std::mem::take(&mut self.restart) {
                self.start(db, locks)
                    .await
                    .map_err(|e| anyhow::anyhow!(e.1))?;
            }
        } else if let Some(next) = self.next_charge
            && tokio::time::Instant::now() >= next
            && self.status.state != "stopping"
        {
            let seconds = 1 + next.elapsed().as_secs();
            if live.access.expired()
                || crate::ssh::charge(db, self.row_id, seconds as i64)
                    .await
                    .is_err()
            {
                worker::request(&live.control, b's', vec![]).await?;
                self.restart = false;
                self.record(db, "stopping", None).await?;
            } else {
                self.next_charge = Some(next + std::time::Duration::from_secs(seconds));
            }
        }
        Ok(())
    }
}

pub(crate) struct Store {
    pub db: SqlitePool,
    pub locks: PathBuf,
    pub machines: BTreeMap<i64, Machine>,
    pub validate: Validator,
    pub describe: crate::Describe,
    pub closing: bool,
    pub bsdkrun: bool,
    pub ssh_cpu_overcommit: bool,
    pub ssh_guest_cpus: Option<u32>,
    _owner: File,
}

async fn assign_public_id(db: &mut sqlx::SqliteConnection, row_id: i64) -> Result<String> {
    loop {
        let id = sqlx::query_scalar("INSERT INTO machine_ids(row_id) VALUES(?) ON CONFLICT(substr(public_id,1,12)) DO NOTHING RETURNING public_id")
            .bind(row_id).fetch_optional(&mut *db).await?;
        if let Some(id) = id {
            return Ok(id);
        }
    }
}

impl Store {
    pub fn resolve(&self, selector: &str) -> Result<i64, Error> {
        // Short decimal selectors from older clients still refer to SQLite row IDs.
        if selector.len() < 12
            && let Ok(id) = selector.parse()
        {
            return self
                .machines
                .get(&id)
                .map(|m| m.row_id)
                .ok_or_else(Error::missing);
        }
        let mut matches = self
            .machines
            .values()
            .filter(|m| m.status.name == selector || m.status.id.starts_with(selector));
        let machine = matches.next().ok_or_else(Error::missing)?;
        if matches.next().is_some() {
            return Err(Error::conflict("ambiguous machine ID prefix"));
        }
        Ok(machine.row_id)
    }

    pub fn available(&self) -> Result<(), Error> {
        if self.closing {
            return Err(Error(
                axum::http::StatusCode::SERVICE_UNAVAILABLE,
                "server is stopping".into(),
            ));
        }
        Ok(())
    }
    pub async fn open(
        path: &Path,
        validate: Validator,
        describe: crate::Describe,
        ssh_cpu_overcommit: bool,
        ssh_guest_cpus: Option<u32>,
        bsdkrun: bool,
    ) -> Result<Self> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(parent)?;
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(path)?;
        let meta = file.metadata()?;
        ensure!(
            meta.is_file()
                && meta.uid() == rustix::process::geteuid().as_raw()
                && meta.mode() & 0o077 == 0,
            "machine database must be an owner-only file"
        );
        drop(file);
        let path = path.canonicalize()?;
        let mut locks = path.as_os_str().to_owned();
        locks.push(".workers");
        let locks = PathBuf::from(locks);
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&locks)?;
        let directory = std::fs::symlink_metadata(&locks)?;
        ensure!(
            directory.is_dir()
                && directory.uid() == rustix::process::geteuid().as_raw()
                && directory.mode() & 0o077 == 0,
            "worker lock directory must be private and owned by the server user"
        );
        // SQLite uses its own locks on the database inode. A separate
        // ownership lock also works on Unix hosts where flock and fcntl interact.
        let owner = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(locks.join("server.lock"))?;
        owner
            .try_lock()
            .context("another server owns the machine database")?;
        let db = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(SqliteConnectOptions::new().filename(path))
            .await?;
        sqlx::query("CREATE TABLE IF NOT EXISTS machines(id INTEGER PRIMARY KEY AUTOINCREMENT, spec TEXT NOT NULL, state TEXT NOT NULL, exit_code INTEGER)").execute(&db).await?;
        crate::names::migrate(&db).await?;
        crate::relocation::migrate(&db).await?;
        crate::ssh::migrate(&db, &locks, Path::new("vendor/build/xnu/root-apfs.img")).await?;
        sqlx::query("CREATE TABLE IF NOT EXISTS branches(machine_id INTEGER PRIMARY KEY REFERENCES machines(id) ON DELETE CASCADE, parent_id INTEGER NOT NULL, checkpoint TEXT NOT NULL UNIQUE)").execute(&db).await?;
        let mut tx = db.begin().await?;
        sqlx::query("CREATE TABLE IF NOT EXISTS machine_ids(row_id INTEGER PRIMARY KEY, public_id TEXT NOT NULL DEFAULT (lower(hex(randomblob(32)))))").execute(&mut *tx).await?;
        sqlx::query("CREATE UNIQUE INDEX IF NOT EXISTS machine_short_ids ON machine_ids(substr(public_id,1,12))").execute(&mut *tx).await?;
        // A branch keeps its parent's identity even after the parent is deleted.
        for id in sqlx::query_scalar("SELECT id FROM machines UNION SELECT parent_id FROM branches EXCEPT SELECT row_id FROM machine_ids")
            .fetch_all(&mut *tx).await? {
            assign_public_id(&mut tx, id).await?;
        }
        tx.commit().await?;

        let mut machines = BTreeMap::new();
        for row in sqlx::query("SELECT EXISTS(SELECT 1 FROM ssh_accounts WHERE machine_id=machines.id) AS ssh_account,id,name,spec,state,exit_code,m.public_id,p.public_id AS parent_public_id,checkpoint FROM machines JOIN machine_ids m ON m.row_id=id LEFT JOIN branches ON machine_id=id LEFT JOIN machine_ids p ON p.row_id=parent_id")
            .fetch_all(&db)
            .await?
        {
            let spec: Spec = serde_json::from_str(row.try_get("spec")?)?;
            ensure!(
                spec.args.first().is_some_and(|arg| arg.starts_with("bsdkrun:")) == bsdkrun,
                "bsdkrun requires a database separate from Wasmtime"
            );
            let id = row.try_get("id")?;
            machines.insert(
                id,
                Machine {
                    row_id: id,
                    ssh_account:row.try_get("ssh_account")?,
                    next_charge:None,
                    checkpoint: row.try_get("checkpoint")?,
                    status: Status {
                        name: row.try_get("name")?,
                        metadata: spec.metadata(describe),
                        id: row.try_get("public_id")?,
                        can_branch: false,
                        can_open_shell: false,
                        parent_id: row.try_get("parent_public_id")?,
                        command: spec.command.clone(),
                        state: row.try_get("state")?,
                        exit_code: row.try_get::<Option<i64>, _>("exit_code")?.map(|v| v as u8),
                    },
                    spec,
                    live: None,
                    log: Log::default(),
                    log_changed: Default::default(),
                    restart: false,
                },
            );
        }
        sqlx::query("UPDATE machines SET state='interrupted',exit_code=NULL WHERE state IN ('running','paused','stopping')")
            .execute(&db).await?;
        for machine in machines.values_mut() {
            if matches!(machine.status.state.as_str(), "running" | "paused" | "stopping") {
                machine.status.state = "interrupted".into();
                machine.status.exit_code = None;
            }
        }
        Ok(Self {
            db,
            locks,
            machines,
            validate,
            describe,
            closing: false,
            ssh_cpu_overcommit,
            ssh_guest_cpus,
            bsdkrun,
            _owner: owner,
        })
    }

    pub(super) async fn install_relocated(
        &mut self,
        key: &str,
        transfer: &str,
        spec: Spec,
        public: &str,
        name: &str,
        guest: &str,
        size: i64,
        daily: i64,
        day: i64,
        used: i64,
    ) -> Result<(), Error> {
        let spec = spec.resolve(self.validate)?;
        let mut tx = self.db.begin().await.map_err(anyhow::Error::from)?;
        let n = sqlx::query("INSERT INTO machines(spec,state,name) VALUES(?,'created',?)")
            .bind(serde_json::to_string(&spec).map_err(anyhow::Error::from)?)
            .bind(name)
            .execute(&mut *tx)
            .await
            .map_err(anyhow::Error::from)?
            .last_insert_rowid();
        // Older rows are kept for branch lineage. Reclaim an inactive ID on a return move only.
        sqlx::query("DELETE FROM machine_ids WHERE public_id=? AND NOT EXISTS(SELECT 1 FROM machines WHERE id=row_id)").bind(public).execute(&mut *tx).await.map_err(anyhow::Error::from)?;
        sqlx::query("INSERT INTO machine_ids(row_id,public_id) VALUES(?,?)")
            .bind(n)
            .bind(public)
            .execute(&mut *tx)
            .await
            .map_err(anyhow::Error::from)?;
        sqlx::query("INSERT INTO ssh_accounts(fingerprint,machine_id,guest,disk_bytes,daily_seconds,day,used) VALUES(?,?,?,?,?,?,?)")
          .bind(key).bind(n).bind(guest).bind(size).bind(daily).bind(day).bind(used).execute(&mut *tx).await.map_err(anyhow::Error::from)?;
        sqlx::query("DELETE FROM ssh_departed WHERE owner=?")
            .bind(key)
            .execute(&mut *tx)
            .await
            .map_err(anyhow::Error::from)?;
        sqlx::query(
            "UPDATE ssh_relocations SET phase='installed' WHERE transfer=? AND phase='receiving'",
        )
        .bind(transfer)
        .execute(&mut *tx)
        .await
        .map_err(anyhow::Error::from)?;
        tx.commit().await.map_err(anyhow::Error::from)?;
        let status = Status {
            name: name.into(),
            id: public.into(),
            metadata: spec.metadata(self.describe),
            parent_id: None,
            can_branch: false,
            can_open_shell: false,
            command: spec.command.clone(),
            state: "created".into(),
            exit_code: None,
        };
        self.machines.insert(
            n,
            Machine {
                row_id: n,
                ssh_account: true,
                next_charge: None,
                checkpoint: None,
                status,
                spec,
                live: None,
                log: Default::default(),
                log_changed: Default::default(),
                restart: false,
            },
        );
        Ok(())
    }

    pub async fn create(
        &mut self,
        spec: Spec,
        branch: Option<(String, i64, &str)>,
        ssh: Option<(&str, &str, u64, u32)>,
    ) -> Result<Status, Error> {
        self.available()?;
        let spec = spec.resolve(self.validate)?;
        let mut tx = self.db.begin().await.map_err(anyhow::Error::from)?;
        let id = sqlx::query("INSERT INTO machines(spec,state) VALUES(?,'created')")
            .bind(serde_json::to_string(&spec).map_err(anyhow::Error::from)?)
            .execute(&mut *tx)
            .await
            .map_err(anyhow::Error::from)?
            .last_insert_rowid();
        if let Some((_, parent, checkpoint)) = &branch {
            sqlx::query("INSERT INTO branches(machine_id,parent_id,checkpoint) VALUES(?,?,?)")
                .bind(id)
                .bind(parent)
                .bind(checkpoint)
                .execute(&mut *tx)
                .await
                .map_err(anyhow::Error::from)?;
        }
        if let Some((key, guest, size, seconds)) = ssh {
            sqlx::query("INSERT INTO ssh_accounts(fingerprint,machine_id,guest,disk_bytes,daily_seconds) VALUES(?,?,?,?,?) ON CONFLICT(fingerprint) DO UPDATE SET machine_id=excluded.machine_id")
                .bind(key).bind(id).bind(guest).bind(size as i64).bind(seconds).execute(&mut *tx).await.map_err(anyhow::Error::from)?;
        }
        let public_id = assign_public_id(&mut tx, id).await?;
        let name = crate::names::assign(&mut tx, id).await?;
        tx.commit().await.map_err(anyhow::Error::from)?;
        let status = Status {
            name,
            metadata: spec.metadata(self.describe),
            can_branch: branch.is_some(),
            can_open_shell: false,
            parent_id: branch.as_ref().map(|(parent, _, _)| parent.clone()),
            id: public_id,
            command: spec.command.clone(),
            state: "created".into(),
            exit_code: None,
        };
        self.machines.insert(
            id,
            Machine {
                row_id: id,
                ssh_account: ssh.is_some(),
                next_charge: None,
                spec,
                checkpoint: branch.map(|(_, _, path)| path.to_owned()),
                status: status.clone(),
                live: None,
                log: Log::default(),
                log_changed: Default::default(),
                restart: false,
            },
        );
        Ok(status)
    }
}

#[cfg(test)]
mod idle_tests {
    use super::*;

    #[test]
    fn stop_only_after_two_days_without_any_attached_terminal() {
        let access = Arc::new(Access::new());
        let age = std::time::Duration::from_secs(48 * 3600);
        let first = access.terminal();
        let second = access.terminal();
        access.activity.lock().unwrap().last_access -= age;
        assert!(!access.expired());
        drop(first);
        access.activity.lock().unwrap().last_access -= age;
        assert!(!access.expired());
        drop(second);
        assert!(!access.expired());
        access.activity.lock().unwrap().last_access -= age;
        assert!(access.expired());
        access.touch();
        assert!(!access.expired());
    }
}
