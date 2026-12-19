// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use anyhow::{Context, Result, ensure};
use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions},
};
use std::{
    net::SocketAddr,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::Path,
    time::Duration,
};

#[derive(Clone)]
pub enum State {
    Local(SqlitePool),
    Remote(super::coordinator::Remote),
}

pub struct Connection {
    state: State,
    id: String,
    peer: SocketAddr,
}

impl State {
    // Gateways sharing this database must serialize automatic claims with
    // dashboard lifecycle actions.
    pub(super) async fn sandbox_lock(&self, owner: &str) -> Result<std::fs::File> {
        self.sharded_lock("claim-locks", owner).await
    }

    pub(super) async fn checkpoint_lock(&self, id: &str) -> Result<std::fs::File> {
        self.sharded_lock("checkpoint-locks", id).await
    }

    async fn sharded_lock(&self, namespace: &str, id: &str) -> Result<std::fs::File> {
        let directory = self
            .db()?
            .connect_options()
            .get_filename()
            .with_extension(namespace);
        let shard = id
            .get(..2)
            .filter(|s| s.bytes().all(|b| b.is_ascii_hexdigit()))
            .context("invalid lock identity")?
            .to_owned();
        tokio::task::spawn_blocking(move || {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&directory)?;
            let file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .mode(0o600)
                .open(directory.join(shard))?;
            file.lock()?;
            Ok(file)
        })
        .await?
    }

    pub async fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)?;
        }
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(path)?;
        let meta = file.metadata()?;
        ensure!(
            meta.is_file() && meta.permissions().mode() & 0o077 == 0,
            "gateway database must be an owner-only file"
        );
        drop(file);
        let db = SqlitePoolOptions::new()
            .max_connections(2)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(path)
                    .journal_mode(SqliteJournalMode::Wal)
                    .busy_timeout(Duration::from_secs(5)),
            )
            .await?;
        sqlx::raw_sql("CREATE TABLE IF NOT EXISTS ssh_workers (
            slot TEXT PRIMARY KEY, identity TEXT NOT NULL UNIQUE, api TEXT NOT NULL UNIQUE, token TEXT);
            CREATE TABLE IF NOT EXISTS ssh_private_workers(
                slot TEXT PRIMARY KEY, owner TEXT NOT NULL, name TEXT NOT NULL, ticket BLOB UNIQUE,
                expires INTEGER NOT NULL, public_key TEXT UNIQUE, identity TEXT, token TEXT, port INTEGER UNIQUE);
            CREATE INDEX IF NOT EXISTS ssh_private_owner ON ssh_private_workers(owner);
            CREATE TABLE IF NOT EXISTS ssh_client_keys (fingerprint TEXT PRIMARY KEY, public_key TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS ssh_worker_weights (slot TEXT PRIMARY KEY REFERENCES ssh_workers(slot), weight INTEGER NOT NULL CHECK(weight > 0));
            CREATE TABLE IF NOT EXISTS ssh_moves(owner TEXT PRIMARY KEY,transfer TEXT NOT NULL UNIQUE,source TEXT NOT NULL,destination TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS ssh_placements (fingerprint TEXT PRIMARY KEY, slot TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS ssh_storage_only(slot TEXT PRIMARY KEY REFERENCES ssh_private_workers(slot) ON DELETE CASCADE);
            CREATE VIEW IF NOT EXISTS ssh_disk_servers AS
                SELECT w.slot,w.identity,w.api,w.token,w.slot AS name,NULL AS owner FROM ssh_workers w
                WHERE NOT EXISTS(SELECT 1 FROM ssh_private_workers p WHERE p.slot=w.slot)
                UNION ALL SELECT p.slot,p.identity,'http://127.0.0.1:'||p.port,p.token,p.name,p.owner
                FROM ssh_private_workers p WHERE p.public_key IS NOT NULL AND p.port IS NOT NULL
                AND NOT EXISTS(SELECT 1 FROM ssh_workers w WHERE w.identity=p.identity AND w.slot!=p.slot)
                AND NOT EXISTS(SELECT 1 FROM ssh_private_workers other WHERE other.owner=p.owner AND other.identity=p.identity AND other.slot!=p.slot);
            CREATE TABLE IF NOT EXISTS ssh_volume_links(token BLOB PRIMARY KEY,seed TEXT NOT NULL,owner TEXT NOT NULL,node TEXT NOT NULL,disk TEXT NOT NULL,instance TEXT NOT NULL,slot TEXT NOT NULL,revoked INTEGER);
            CREATE UNIQUE INDEX IF NOT EXISTS ssh_volume_link_disk ON ssh_volume_links(owner,node,disk,instance) WHERE revoked IS NULL;
            CREATE TABLE IF NOT EXISTS ssh_volume_nodes(owner TEXT NOT NULL,slot TEXT NOT NULL,node TEXT NOT NULL,PRIMARY KEY(owner,slot,node));
            CREATE TABLE IF NOT EXISTS ssh_workspaces(id TEXT PRIMARY KEY, fingerprint TEXT NOT NULL, ticket BLOB, session BLOB, expires INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS ssh_workspace_keys(
                workspace TEXT PRIMARY KEY REFERENCES ssh_workspaces(id) ON DELETE CASCADE,
                public_key BLOB NOT NULL, valid_until INTEGER NOT NULL, challenge TEXT, challenge_until INTEGER);
            CREATE INDEX IF NOT EXISTS ssh_workspace_expiry ON ssh_workspaces(expires);
            CREATE TABLE IF NOT EXISTS ssh_disk_shares(
                token TEXT PRIMARY KEY, publisher TEXT NOT NULL, source TEXT NOT NULL,
                instance TEXT NOT NULL UNIQUE, slot TEXT NOT NULL, guest TEXT NOT NULL,
                ready INTEGER NOT NULL DEFAULT 0);
            CREATE INDEX IF NOT EXISTS ssh_disk_shares_publisher ON ssh_disk_shares(publisher);
            CREATE TABLE IF NOT EXISTS ssh_branch_logins(owner TEXT PRIMARY KEY, login TEXT NOT NULL UNIQUE);
            CREATE TABLE IF NOT EXISTS ssh_guest_owners(owner TEXT PRIMARY KEY,fingerprint TEXT NOT NULL,guest TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS ssh_registration_policy (
                singleton INTEGER PRIMARY KEY CHECK(singleton=1), paused INTEGER NOT NULL CHECK(paused IN (0,1)));
            INSERT OR IGNORE INTO ssh_registration_policy VALUES(1,0);
            CREATE TABLE IF NOT EXISTS ssh_registrations (
                fingerprint TEXT PRIMARY KEY, admitted_at INTEGER NOT NULL DEFAULT (unixepoch()));
            CREATE INDEX IF NOT EXISTS ssh_registrations_time ON ssh_registrations(admitted_at);
            CREATE INDEX IF NOT EXISTS ssh_placements_slot ON ssh_placements(slot);
            CREATE TABLE IF NOT EXISTS ssh_rex_names (number INTEGER PRIMARY KEY, machine TEXT NOT NULL UNIQUE);
            CREATE TABLE IF NOT EXISTS ssh_sdk_keys (
                id TEXT PRIMARY KEY, fingerprint TEXT NOT NULL, name TEXT NOT NULL,
                digest BLOB NOT NULL UNIQUE, created_at INTEGER NOT NULL DEFAULT (unixepoch()));
            CREATE INDEX IF NOT EXISTS ssh_sdk_keys_owner ON ssh_sdk_keys(fingerprint);
            CREATE TABLE IF NOT EXISTS ssh_sdk_sandboxes (
                owner TEXT PRIMARY KEY, fingerprint TEXT NOT NULL, name TEXT NOT NULL,
                guest TEXT NOT NULL, UNIQUE(fingerprint,name));
            CREATE TABLE IF NOT EXISTS ssh_stopped_sandboxes (owner TEXT PRIMARY KEY);
            CREATE TABLE IF NOT EXISTS ssh_rex_hosts (owner TEXT PRIMARY KEY, host TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS ssh_events (
            id INTEGER PRIMARY KEY, timestamp INTEGER NOT NULL DEFAULT (unixepoch()), connection TEXT NOT NULL,
            peer TEXT NOT NULL, event TEXT NOT NULL, fingerprint TEXT, machine_id TEXT, reason TEXT);
            CREATE INDEX IF NOT EXISTS ssh_events_time ON ssh_events(timestamp);
            CREATE INDEX IF NOT EXISTS ssh_usage_time ON ssh_events(fingerprint,timestamp)
                WHERE event IN ('authenticated','shell_opened');
            CREATE TABLE IF NOT EXISTS ssh_rate_limits (
            scope TEXT NOT NULL, subject TEXT NOT NULL, next_ms REAL NOT NULL, PRIMARY KEY(scope, subject));
            CREATE TABLE IF NOT EXISTS ssh_tabs (
            slot TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE, owner TEXT NOT NULL, instance TEXT NOT NULL,
            ticket TEXT, token TEXT NOT NULL, port INTEGER, created INTEGER NOT NULL, last_seen INTEGER NOT NULL,
            state TEXT NOT NULL CHECK(state IN ('pending','live','closed')));
            CREATE TABLE IF NOT EXISTS ssh_tab_links (
            link_hash TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE, owner TEXT NOT NULL, instance TEXT NOT NULL,
            created INTEGER NOT NULL, last_seen INTEGER NOT NULL);")
            .execute(&db).await?;
        Ok(Self::Local(db))
    }

    pub(super) fn db(&self) -> Result<&SqlitePool> {
        match self {
            Self::Local(db) => Ok(db),
            Self::Remote(_) => anyhow::bail!("local coordinator database required"),
        }
    }

    pub(super) async fn sandbox_stopped(&self, owner: &str) -> Result<bool> {
        Ok(sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM ssh_stopped_sandboxes WHERE owner=?)",
        )
        .bind(owner)
        .fetch_one(self.db()?)
        .await?)
    }

    pub(super) async fn set_sandbox_stopped(&self, owner: &str, stopped: bool) -> Result<()> {
        let sql = if stopped {
            "INSERT OR IGNORE INTO ssh_stopped_sandboxes(owner) VALUES(?)"
        } else {
            "DELETE FROM ssh_stopped_sandboxes WHERE owner=?"
        };
        sqlx::query(sql).bind(owner).execute(self.db()?).await?;
        Ok(())
    }

    pub(super) async fn branch_login(&self, fingerprint: &str, login: &str) -> Result<Option<(String,String)>> {
        if let Self::Remote(remote) = self {
            return remote.call("branch-login", serde_json::json!([fingerprint, login])).await;
        }
        Ok(sqlx::query_as("SELECT g.owner,g.guest FROM ssh_branch_logins l JOIN ssh_guest_owners g USING(owner) JOIN ssh_placements p ON p.fingerprint=g.owner WHERE g.fingerprint=? AND l.login=?")
            .bind(fingerprint).bind(login).fetch_optional(self.db()?).await?)
    }

    pub(super) async fn rex_name(&self, machine: &str) -> Result<String> {
        if let Self::Remote(remote) = self {
            return remote.call("rex-name", serde_json::json!(machine)).await;
        }
        let db = self.db()?;
        sqlx::query("INSERT INTO ssh_rex_names(machine) VALUES(?) ON CONFLICT(machine) DO NOTHING")
            .bind(machine)
            .execute(db)
            .await?;
        let number: i64 = sqlx::query_scalar("SELECT number FROM ssh_rex_names WHERE machine=?")
            .bind(machine)
            .fetch_one(db)
            .await?;
        Ok(rex_machine_name(number))
    }

    pub(super) async fn rex_host(&self, owner: &str, candidate: &str) -> Result<String> {
        if let Self::Remote(remote) = self {
            return remote
                .call("rex-host", serde_json::json!([owner, candidate]))
                .await;
        }
        sqlx::query("INSERT OR IGNORE INTO ssh_rex_hosts(owner,host) VALUES(?,?)")
            .bind(owner)
            .bind(candidate)
            .execute(self.db()?)
            .await?;
        Ok(
            sqlx::query_scalar("SELECT host FROM ssh_rex_hosts WHERE owner=?")
                .bind(owner)
                .fetch_one(self.db()?)
                .await?,
        )
    }
    pub fn connection(&self, peer: SocketAddr) -> Connection {
        Connection {
            state: self.clone(),
            id: format!("{:032x}", rand::random::<u128>()),
            peer,
        }
    }

    // Virtual arrival time implements a token bucket with a full minute of burst.
    // The conditional UPSERT reserves a token atomically across connections and processes.
    pub async fn admit(&self, scope: &str, subject: &str, per_minute: u32) -> Result<bool> {
        if let Self::Remote(remote) = self {
            return remote
                .call(
                    "admit",
                    serde_json::json!({"scope":scope,"subject":subject}),
                )
                .await;
        }
        let interval = Duration::from_secs_f64(60.0 / f64::from(per_minute));
        let mut conn = self.db()?.acquire().await?;
        Self::admit_every(&mut conn, scope, subject, interval, per_minute).await
    }

    // The same bucket with an explicit refill interval and burst, for limits
    // slower than one per minute. Local databases only.
    pub(super) async fn admit_every(
        conn: &mut sqlx::SqliteConnection,
        scope: &str,
        subject: &str,
        every: Duration,
        burst: u32,
    ) -> Result<bool> {
        let interval = every.as_secs_f64() * 1000.0;
        let result = sqlx::query(
            "INSERT INTO ssh_rate_limits(scope,subject,next_ms)
            VALUES(?,?,CAST(unixepoch('subsec')*1000 AS INTEGER)+?)
            ON CONFLICT(scope,subject) DO UPDATE SET next_ms=max(next_ms+?,excluded.next_ms)
            WHERE next_ms+? <= excluded.next_ms+?",
        )
        .bind(scope)
        .bind(subject)
        .bind(interval)
        .bind(interval)
        .bind(interval)
        .bind((f64::from(burst) - 1.0) * interval)
        .execute(conn)
        .await?;
        Ok(result.rows_affected() == 1)
    }

    /// The loopback route of a live tab worker by SSH username: its owner key,
    /// proxy port and bearer token. Only tabs whose tunnel is up or within its
    /// reconnection grace have a port.
    pub(super) async fn tab_route(&self, name: &str) -> Result<Option<(String, u16, String)>> {
        let Self::Local(db) = self else { return Ok(None) };
        Ok(sqlx::query_as(
            "SELECT owner,port,token FROM ssh_tabs WHERE name=? AND port IS NOT NULL AND state IN ('live','closed')",
        )
        .bind(name)
        .fetch_optional(db)
        .await?)
    }

    pub async fn prune(&self) -> Result<()> {
        if matches!(self, Self::Remote(_)) {
            return Ok(());
        }
        sqlx::query("DELETE FROM ssh_rate_limits WHERE next_ms <= CAST(unixepoch('subsec')*1000 AS INTEGER)").execute(self.db()?).await?;
        sqlx::query("DELETE FROM ssh_events WHERE timestamp < unixepoch()-604800")
            .execute(self.db()?)
            .await?;
        Ok(())
    }
}
impl Connection {
    pub async fn event(
        &self,
        event: &str,
        key: Option<&str>,
        machine: Option<&str>,
        reason: Option<&str>,
    ) {
        self.record(event, key, machine, reason, None).await;
    }

    pub async fn assigned(&self, fingerprint: &str, public_key: &str, machine: &str) {
        self.record(
            "machine_assigned",
            Some(fingerprint),
            Some(machine),
            None,
            Some(public_key),
        )
        .await;
    }

    async fn record(
        &self,
        event: &str,
        key: Option<&str>,
        machine: Option<&str>,
        reason: Option<&str>,
        public_key: Option<&str>,
    ) {
        if reason.is_some() {
            tracing::warn!(connection=%self.id,peer=%self.peer,event,fingerprint=key,machine_id=machine,reason);
        } else {
            tracing::info!(connection=%self.id,peer=%self.peer,event,fingerprint=key,machine_id=machine);
        }
        let record = super::coordinator::Event {
            connection: self.id.clone(),
            peer: self.peer,
            event: event.into(),
            key: key.map(str::to_owned),
            machine: machine.map(str::to_owned),
            reason: reason.map(str::to_owned),
            public_key: public_key.map(str::to_owned),
        };
        let result = match &self.state {
            State::Remote(remote) => remote.call::<()>("event", serde_json::json!(record)).await,
            State::Local(db) => record.write(db).await,
        };
        if let Err(e) = result {
            tracing::error!(error=%e,"gateway event write failed");
        }
    }
}

// These lists and their order are part of the persistent name format. Tab
// worker names (workspace::tabs) draw from the same words.
pub(crate) const TAB_ADJECTIVES: [&str; 16] = [
    "amber", "brisk", "calm", "coral", "dusky", "golden", "green", "lunar", "misty", "quiet",
    "silver", "snowy", "solar", "swift", "tawny", "velvet",
];
pub(crate) const TAB_ANIMALS: [&str; 16] = [
    "badger", "crane", "dolphin", "falcon", "finch", "fox", "gecko", "heron", "ibis", "lynx",
    "otter", "owl", "panda", "raven", "seal", "wren",
];
fn rex_machine_name(number: i64) -> String {
    const FIRST: [&str; 16] = TAB_ADJECTIVES;
    const LAST: [&str; 16] = TAB_ANIMALS;
    let index = (number - 1) as u64;
    let cycle = (FIRST.len() * LAST.len()) as u64;
    // A permutation spreads consecutive assignments across both word lists.
    let pair = ((index % cycle) * 37 % cycle) as usize;
    let mut words = Vec::new();
    let mut generation = index / cycle;
    while generation > 0 {
        generation -= 1;
        words.push(FIRST[(generation % FIRST.len() as u64) as usize]);
        generation /= FIRST.len() as u64;
    }
    words.extend([FIRST[pair / LAST.len()], LAST[pair % LAST.len()]]);
    words.join("-")
}

#[cfg(test)]
mod rex_name_tests {
    use super::*;
    use std::collections::HashSet;

    #[tokio::test]
    async fn reservations_survive_races_and_reopens() -> Result<()> {
        let path = std::env::temp_dir().join(format!("unkernel-rex-{}.db", rand::random::<u128>()));
        let state = State::open(&path).await?;
        let (first, again, other) = tokio::try_join!(
            state.rex_name("12345678-one"),
            state.rex_name("12345678-one"),
            state.rex_name("12345678-two")
        )?;
        assert_eq!(first, again);
        assert_ne!(first, other);
        state.db()?.close().await;
        let reopened = State::open(&path).await?;
        assert_eq!(first, reopened.rex_name("12345678-one").await?);
        reopened.db()?.close().await;
        std::fs::remove_file(path)?;
        Ok(())
    }

    #[tokio::test]
    async fn explicit_stop_survives_reopen_and_only_affects_its_owner() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("coordinator.db");
        let state = State::open(&path).await?;
        assert!(!state.sandbox_stopped("first").await?);
        state.set_sandbox_stopped("first", true).await?;
        state.db()?.close().await;
        let state = State::open(&path).await?;
        assert!(state.sandbox_stopped("first").await?);
        assert!(!state.sandbox_stopped("second").await?);
        state.set_sandbox_stopped("first", false).await?;
        assert!(!state.sandbox_stopped("first").await?);
        Ok(())
    }

    #[test]
    fn word_names_remain_unique_across_cycles() {
        let names: HashSet<_> = (1..=65536).map(rex_machine_name).collect();
        assert_eq!(names.len(), 65536);
        assert_eq!(rex_machine_name(257), "amber-amber-badger");
    }
}
