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
pub(crate) type Log = Arc<Mutex<Output>>;
pub(crate) struct Live {
    pub sockets: tempfile::TempDir,
    pub child: Child,
    pub control: mpsc::Sender<worker::Request>,
    pub drain: tokio::task::JoinHandle<()>,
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
    ssh_account: bool,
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
            && self
                .live
                .as_ref()
                .is_some_and(|l| l.sockets.path().join("tty.sock").exists());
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

    fn spawn(&mut self, locks: &Path) -> Result<()> {
        let sockets = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()?;
        let mut worker = Command::new(std::env::current_exe()?);
        worker
            .arg("api-worker")
            .arg("--lock")
            .arg(locks.join(self.row_id.to_string()))
            .arg("--")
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
        if self.ssh_account {
            crate::ssh::charge(db, self.row_id, 1).await?;
            self.next_charge =
                Some(tokio::time::Instant::now() + std::time::Duration::from_secs(1));
        }
        self.record(db, "running", None).await?;
        if let Err(e) = self.spawn(locks) {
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
            if crate::ssh::charge(db, self.row_id, seconds as i64)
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
    pub async fn open(path: &Path, validate: Validator, describe: crate::Describe) -> Result<Self> {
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
        crate::ssh::migrate(&db).await?;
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
        sqlx::query("UPDATE machines SET state='interrupted',exit_code=NULL WHERE state IN ('running','paused','stopping')").execute(&db).await?;
        let mut machines = BTreeMap::new();
        for row in sqlx::query("SELECT EXISTS(SELECT 1 FROM ssh_accounts WHERE machine_id=machines.id) AS ssh_account,id,name,spec,state,exit_code,m.public_id,p.public_id AS parent_public_id,checkpoint FROM machines JOIN machine_ids m ON m.row_id=id LEFT JOIN branches ON machine_id=id LEFT JOIN machine_ids p ON p.row_id=parent_id")
            .fetch_all(&db)
            .await?
        {
            let spec: Spec = serde_json::from_str(row.try_get("spec")?)?;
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
        Ok(Self {
            db,
            locks,
            machines,
            validate,
            describe,
            closing: false,
            _owner: owner,
        })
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
