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
pub struct State(SqlitePool);

pub struct Connection {
    state: State,
    id: String,
    peer: SocketAddr,
}

impl State {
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
        let db = SqlitePoolOptions::new()
            .max_connections(2)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(path)
                    .journal_mode(SqliteJournalMode::Wal)
                    .busy_timeout(Duration::from_secs(5)),
            )
            .await?;
        sqlx::raw_sql("CREATE TABLE IF NOT EXISTS ssh_events (
            id INTEGER PRIMARY KEY, timestamp INTEGER NOT NULL DEFAULT (unixepoch()), connection TEXT NOT NULL,
            peer TEXT NOT NULL, event TEXT NOT NULL, fingerprint TEXT, machine_id TEXT, reason TEXT);
            CREATE INDEX IF NOT EXISTS ssh_events_time ON ssh_events(timestamp);
            CREATE TABLE IF NOT EXISTS ssh_rate_limits (
            scope TEXT NOT NULL, subject TEXT NOT NULL, next_ms REAL NOT NULL, PRIMARY KEY(scope, subject));")
            .execute(&db).await?;
        Ok(Self(db))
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
        let interval = 60_000.0 / f64::from(per_minute);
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
        .bind((f64::from(per_minute) - 1.0) * interval)
        .execute(&self.0)
        .await?;
        Ok(result.rows_affected() == 1)
    }

    pub async fn prune(&self) -> Result<()> {
        sqlx::query("DELETE FROM ssh_rate_limits WHERE next_ms <= CAST(unixepoch('subsec')*1000 AS INTEGER)").execute(&self.0).await?;
        sqlx::query("DELETE FROM ssh_events WHERE timestamp < unixepoch()-604800")
            .execute(&self.0)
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
        if reason.is_some() {
            tracing::warn!(connection=%self.id,peer=%self.peer,event,fingerprint=key,machine_id=machine,reason);
        } else {
            tracing::info!(connection=%self.id,peer=%self.peer,event,fingerprint=key,machine_id=machine);
        }
        let result=sqlx::query("INSERT INTO ssh_events(connection,peer,event,fingerprint,machine_id,reason) VALUES(?,?,?,?,?,?)")
            .bind(&self.id).bind(self.peer.to_string()).bind(event).bind(key).bind(machine).bind(reason)
            .execute(&self.state.0).await.context("write SSH gateway event");
        if let Err(e) = result {
            tracing::error!(error=%e,"gateway event write failed");
        }
    }
}
