// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use super::{Backend, State};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{os::unix::fs::OpenOptionsExt, path::PathBuf, sync::Arc};

#[derive(Clone)]
pub(super) struct Node {
    pub slot: String,
    pub identity: String,
    pub api: String,
    pub token: Option<String>,
}

impl Node {
    async fn request(
        &self,
        backend: &Backend,
        key: &str,
        id: &str,
        op: &str,
        mut body: Value,
    ) -> Result<Value> {
        let token = self.token.clone().unwrap_or_else(|| backend.token.clone());
        let url =
            url::Url::parse(&self.api)?.join(&format!("/v1/ssh-relocations/{key}/{id}/{op}"))?;
        let http = backend.http.clone();
        body["node"] = json!(self.identity);
        tokio::task::spawn_blocking(move || {
            let mut reply = http
                .post(url.as_str())
                .header("Authorization", format!("Bearer {token}"))
                .send_json(body)
                .map_err(super::worker_error)?;
            let status = reply.status();
            let value: Value = reply
                .body_mut()
                .with_config()
                .limit(12 * 1024 * 1024)
                .read_json()?;
            ensure!(
                status.is_success(),
                "{}",
                value["error"]
                    .as_str()
                    .unwrap_or("worker rejected migration")
            );
            Ok(value)
        })
        .await?
    }
    pub(super) async fn eligibility(
        &self,
        backend: &Backend,
        quota: Value,
        moving: bool,
    ) -> Availability {
        let api = self.api.clone();
        let token = self.token.clone().unwrap_or_else(|| backend.token.clone());
        let want = self.identity.clone();
        let result = tokio::task::spawn_blocking(move || -> Result<Availability> {
            let url = url::Url::parse(&api)?.join("/v1/ssh-node")?;
            let http = super::cluster::client();
            if moving {
                let node: Value = http
                    .get(url.as_str())
                    .header("Authorization", format!("Bearer {token}"))
                    .call()
                    .map_err(super::worker_error)?
                    .body_mut()
                    .read_json()?;
                if node["id"] != want || node["relocation"] != 1 {
                    return Ok(Availability::Unready);
                }
            }
            let actual = http
                .post(url.as_str())
                .header("Authorization", format!("Bearer {token}"))
                .send_json(quota);
            match actual {
                Err(ureq::Error::StatusCode(429)) => Ok(Availability::Full),
                Err(e) => Err(super::worker_error(e)),
                Ok(mut response) => Ok(if response.body_mut().read_json::<String>()? == want {
                    Availability::Ready
                } else {
                    Availability::Unready
                }),
            }
        })
        .await;
        match result {
            Ok(Ok(state)) => state,
            Ok(Err(e))
                if matches!(
                    e.to_string().as_str(),
                    super::WORKER_SLOW | super::WORKER_UNAVAILABLE
                ) =>
            {
                Availability::Offline
            }
            _ => Availability::Unready,
        }
    }
}

#[derive(PartialEq)]
pub(super) enum Availability {
    Ready,
    Full,
    Offline,
    Unready,
}

#[derive(Default)]
pub(super) struct Shortage {
    full: usize,
    offline: usize,
    unready: usize,
}
impl Shortage {
    pub fn count(&mut self, reason: Availability) {
        match reason {
            Availability::Ready => {}
            Availability::Full => self.full += 1,
            Availability::Offline => self.offline += 1,
            Availability::Unready => self.unready += 1,
        }
    }
    pub fn message(&self, guest: &str) -> String {
        let total = self.full + self.offline + self.unready;
        if total == 0 {
            return format!(
                "resource limit reached: no workers are configured for {guest}. Contact the administrator."
            );
        }
        if total == 1 && self.offline == 1 {
            return format!("{guest} worker is unavailable; try again when it is reachable");
        }
        let mut reasons = Vec::new();
        if self.full > 0 {
            reasons.push(format!("{} at capacity", self.full));
        }
        if self.offline > 0 {
            reasons.push(format!("{} unreachable or timed out", self.offline));
        }
        if self.unready > 0 {
            reasons.push(format!("{} rejected the worker check", self.unready));
        }
        format!(
            "resource limit reached: no worker can start {guest} right now ({}). Please try again later.",
            reasons.join(", ")
        )
    }
}
#[derive(Serialize, Deserialize)]
pub(super) struct Retry {
    pub key: String,
    pub from: String,
    pub guest: String,
}

impl Backend {
    /// Whether one pinned worker hosts this profile, so it cannot relocate.
    pub(super) fn is_pinned_profile(&self) -> bool {
        self.quota["guest"].as_str().is_some_and(super::config::pinned_profile)
    }

    pub(super) async fn overflow(self: &Arc<Self>, key: &str, source: &str) -> Result<Arc<Self>> {
        ensure!(
            !self.is_pinned_profile(),
            "The only configured worker has insufficient capacity for this guest. Please try again later."
        );
        if let State::Remote(remote) = &self.state {
            let route: super::coordinator::Route = remote
                .call(
                    "relocate",
                    json!(Retry {
                        key: key.into(),
                        from: source.into(),
                        guest: self.quota["guest"]
                            .as_str()
                            .context("missing guest")?
                            .into()
                    }),
                )
                .await?;
            let mut next = (**self).clone();
            next.api = route.api;
            next.token = route.token;
            next.node_id = route.node_id;
            next.quota = route.quota;
            return Ok(Arc::new(next));
        }
        let db = self.state.db()?;
        let private: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM ssh_placements WHERE fingerprint=? AND slot GLOB 'private-*')")
            .bind(key).fetch_one(db).await?;
        ensure!(!private, "private worker unavailable or full");
        // All local gateway processes use the same coordinator DB and lock directory.
        let path: String =
            sqlx::query_scalar("SELECT file FROM pragma_database_list WHERE name='main'")
                .fetch_one(db)
                .await?;
        let mut lockdir = PathBuf::from(path).into_os_string();
        lockdir.push(".relocations");
        let lockdir = PathBuf::from(lockdir);
        std::fs::create_dir_all(&lockdir)?;
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(lockdir.join(key))?;
        loop {
            match lock.try_lock() {
                Ok(()) => break,
                Err(std::fs::TryLockError::WouldBlock) => {
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                }
                Err(std::fs::TryLockError::Error(error)) => return Err(error.into()),
            }
        }
        let owner = self
            .assigned(key)
            .await?
            .context("guest placement is missing")?;
        if owner.node_id.as_deref() != Some(source) {
            return Ok(owner);
        }
        let rows:Vec<(String,String,String,Option<String>)>=sqlx::query_as("SELECT w.slot,w.identity,w.api,w.token FROM ssh_workers w LEFT JOIN ssh_worker_weights v ON w.slot=v.slot ORDER BY (SELECT count(*) FROM ssh_placements p WHERE p.slot=w.slot)*1.0/coalesce(v.weight,1),w.slot").fetch_all(db).await?;
        let nodes: Vec<_> = rows
            .into_iter()
            .map(|(slot, identity, api, token)| Node {
                slot,
                identity,
                api,
                token,
            })
            .collect();
        let src = nodes
            .iter()
            .find(|n| n.identity == source)
            .context("original worker is no longer registered")?;
        let pending: Option<(String, String)> =
            sqlx::query_as("SELECT transfer,destination FROM ssh_moves WHERE owner=? AND source=?")
                .bind(key)
                .bind(&src.slot)
                .fetch_optional(db)
                .await?;
        let (id, dst) = if let Some((id, slot)) = pending {
            (
                id,
                nodes
                    .iter()
                    .find(|n| n.slot == slot)
                    .context("destination is no longer registered")?,
            )
        } else {
            let id: String = sqlx::query_scalar("SELECT lower(hex(randomblob(32)))")
                .fetch_one(db)
                .await?;
            let preview = src.request(self, key, &id, "preview", json!({})).await?;
            let mut quota = self.quota.clone();
            if !preview.is_null() {
                ensure!(
                    preview["guest"] == quota["guest"],
                    "existing guest profile differs from request"
                );
                quota["cpus"] = preview["cpus"].clone();
                quota["memory_mib"] = preview["memory"].clone();
            }
            let mut selected = None;
            let mut shortage = Shortage::default();
            shortage.count(Availability::Full);
            let mut probes = tokio::task::JoinSet::new();
            for (rank, n) in nodes.iter().enumerate() {
                if n.slot == src.slot
                    || self
                        .pinned_workers()
                        .is_some_and(|pins| !pins.contains(&n.identity))
                {
                    continue;
                }
                let node = n.clone();
                let profile = self.clone();
                let quota = if preview.is_null() {
                    self.quota_for_worker(&node.identity)
                } else {
                    quota.clone()
                };
                probes.spawn(async move { (rank, node.eligibility(&profile, quota, true).await) });
            }
            while let Some(result) = probes.join_next().await {
                let (rank, status) = result?;
                if status == Availability::Ready {
                    selected = Some(selected.map_or(rank, |old: usize| old.min(rank)));
                }
                shortage.count(status);
            }
            let n = &nodes[selected.ok_or_else(|| {
                anyhow::anyhow!(shortage.message(quota["guest"].as_str().unwrap_or("the guest")))
            })?];
            sqlx::query("INSERT INTO ssh_moves(owner,transfer,source,destination) VALUES(?,?,?,?)")
                .bind(key)
                .bind(&id)
                .bind(&src.slot)
                .bind(&n.slot)
                .execute(db)
                .await?;
            (id, n)
        };
        let manifest = src.request(self, key, &id, "export", json!({})).await?;
        if !manifest.is_null() {
            ensure!(
                manifest["guest"] == self.quota["guest"],
                "existing guest profile differs from request"
            )
        }
        let size = manifest["bytes"].as_u64().unwrap_or(0);
        let prepared = dst
            .request(self, key, &id, "prepare", json!({"manifest":manifest}))
            .await;
        let mut offset = match prepared {
            Ok(cursor) => cursor.as_u64().context("invalid transfer cursor")?,
            Err(e) => {
                // An ambiguous response may mean preparation succeeded. Only
                // release the source after the destination confirms cancellation.
                if dst
                    .request(self, key, &id, "cancel", json!({}))
                    .await
                    .is_ok()
                {
                    src.request(self, key, &id, "cancel", json!({})).await?;
                    sqlx::query("DELETE FROM ssh_moves WHERE transfer=?")
                        .bind(&id)
                        .execute(db)
                        .await?;
                }
                return Err(e);
            }
        };
        while offset < size {
            let block = src
                .request(self, key, &id, "read", json!({"offset":offset}))
                .await?;
            let next = dst
                .request(self, key, &id, "write", block)
                .await?
                .as_u64()
                .context("invalid transfer cursor")?;
            ensure!(next > offset && next <= size, "invalid transfer progress");
            offset = next;
        }
        dst.request(
            self,
            key,
            &id,
            "install",
            json!({"template":self.quota["template"]}),
        )
        .await?;
        src.request(self, key, &id, "retire", json!({})).await?;
        let mut tx = db.begin().await?;
        let updated =
            sqlx::query("UPDATE ssh_placements SET slot=? WHERE fingerprint=? AND slot=?")
                .bind(&dst.slot)
                .bind(key)
                .bind(&src.slot)
                .execute(&mut *tx)
                .await?;
        ensure!(
            updated.rows_affected() == 1,
            "guest placement changed during migration"
        );
        sqlx::query("DELETE FROM ssh_moves WHERE owner=? AND transfer=?")
            .bind(key)
            .bind(&id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        tracing::info!(source=%src.slot,destination=%dst.slot,bytes=size,"moved stopped SSH guest");
        self.assigned(key)
            .await?
            .context("missing migrated placement")
    }
}
