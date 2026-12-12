// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use super::{Backend, Options, State, default_path};
use anyhow::{Context, Result, bail, ensure};
use clap::Args;
use serde::Deserialize;
use std::{path::PathBuf, sync::Arc, time::Duration};
use url::Url;

#[derive(Args)]
pub struct Join {
    /// Worker machine API URL reachable from this gateway. Set UNKERNEL_WORKER_TOKEN.
    worker: Url,
    /// Relative placement weight. New workers default to 1; rejoining preserves the weight unless set.
    #[arg(long)]
    weight: Option<std::num::NonZeroU32>,
    /// Same configuration file used by ssh-server.
    #[arg(long)]
    config: Option<PathBuf>,
    /// Override the gateway's primary machine API.
    #[arg(long)]
    api: Option<Url>,
    /// Override the gateway SQLite database path.
    #[arg(long)]
    gateway_database: Option<PathBuf>,
}

#[derive(Deserialize)]
struct Inventory {
    id: String,
    keys: Vec<String>,
}

pub(super) fn client() -> ureq::Agent {
    ureq::Agent::config_builder()
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .new_agent()
}

fn inventory(api: &Url, token: &str) -> Result<Inventory> {
    ensure!(
        matches!(api.scheme(), "http" | "https")
            && api.host().is_some()
            && api.username().is_empty()
            && api.password().is_none()
            && api.path() == "/"
            && api.query().is_none()
            && api.fragment().is_none(),
        "expected an HTTP(S) API origin"
    );
    Ok(client()
        .get(api.join("/v1/ssh-node")?.as_str())
        .header("Authorization", format!("Bearer {token}"))
        .call()
        .context("read worker identity and existing SSH accounts; check API version and token")?
        .body_mut()
        .read_json()?)
}

impl Join {
    pub async fn run(self) -> Result<()> {
        let config = Options::from_file(self.config).resolve()?;
        ensure!(
            config.coordinator.is_none(),
            "run join on the coordinator host with its gateway config"
        );
        let primary = self.api.unwrap_or(config.api);
        let path = self
            .gateway_database
            .or(config.gateway_database)
            .map(Ok)
            .unwrap_or_else(|| default_path("ssh-gateway.sqlite3"))?;
        let db = State::open(&path).await?;
        let worker = self.worker;
        let primary_token = std::env::var("UNKERNEL_API_TOKEN")
            .context("set UNKERNEL_API_TOKEN for the primary API")?;
        let nodes = tokio::task::spawn_blocking({
            let worker = worker.clone();
            move || -> Result<_> {
                let home = inventory(&primary, &primary_token)?;
                let mut nodes = vec![("primary".to_owned(), home, primary.clone(), None)];
                if worker != primary {
                    let token = std::env::var("UNKERNEL_WORKER_TOKEN")
                        .context("set UNKERNEL_WORKER_TOKEN for the joining API")?;
                    let remote = inventory(&worker, &token)?;
                    ensure!(
                        nodes[0].1.id != remote.id,
                        "worker and primary use the same machine database"
                    );
                    nodes.push((remote.id.clone(), remote, worker, Some(token)));
                }
                Ok(nodes)
            }
        })
        .await??;
        let mut tx = db.db()?.begin().await?;
        for (slot, node, url, secret) in &nodes {
            let updated = sqlx::query("INSERT INTO ssh_workers(slot,identity,api,token) VALUES(?,?,?,?)
                ON CONFLICT(slot) DO UPDATE SET api=excluded.api,token=excluded.token WHERE identity=excluded.identity")
                .bind(slot).bind(&node.id).bind(url.as_str()).bind(secret).execute(&mut *tx).await?;
            ensure!(
                updated.rows_affected() == 1,
                "registered machine database identity changed"
            );
            if url == &worker
                && let Some(weight) = self.weight
            {
                sqlx::query("INSERT INTO ssh_worker_weights(slot,weight) VALUES(?,?) ON CONFLICT(slot) DO UPDATE SET weight=excluded.weight")
                    .bind(slot).bind(i64::from(weight.get())).execute(&mut *tx).await?;
            }
            for key in &node.keys {
                let updated = sqlx::query("INSERT INTO ssh_placements VALUES(?,?) ON CONFLICT(fingerprint) DO UPDATE SET slot=excluded.slot WHERE slot=excluded.slot")
                    .bind(key).bind(slot).execute(&mut *tx).await?;
                ensure!(
                    updated.rows_affected() == 1,
                    "SSH account already belongs to a different worker"
                );
            }
        }
        tx.commit().await?;
        println!("Joined worker at {worker}");
        Ok(())
    }
}

impl Backend {
    pub(super) fn quota_for_worker(&self, identity: &str) -> serde_json::Value {
        let mut quota = self.quota.clone();
        if let Some(cpus) = self.worker_cpus.get(identity) {
            quota["cpus"] = serde_json::json!(cpus.get());
        }
        if let Some(guest) = quota["guest"].as_str()
            && let Some(memory) = self
                .worker_memory_mib
                .get(identity)
                .and_then(|guests| guests.get(guest))
        {
            quota["memory_mib"] = serde_json::json!(memory.get());
        }
        quota
    }

    pub(super) fn pinned_workers(&self) -> Option<&std::collections::HashSet<String>> {
        self.guest_workers.get(self.quota["guest"].as_str()?)
    }

    pub(super) async fn assigned(self: &Arc<Self>, key: &str) -> Result<Option<Arc<Self>>> {
        let row: Option<(String, Option<String>, Option<String>, Option<String>)> =
            sqlx::query_as("SELECT p.slot,w.identity,w.api,w.token FROM ssh_placements p LEFT JOIN ssh_workers w ON w.slot=p.slot WHERE p.fingerprint=?")
            .bind(key).fetch_optional(self.state.db()?).await?;
        let Some((slot, identity, api, token)) = row else {
            return Ok(None);
        };
        if slot.starts_with("private-") {
            let route: Option<(u16, String, String)> = sqlx::query_as(
                "SELECT w.port,w.identity,w.token FROM ssh_private_workers w
                 JOIN ssh_guest_owners g ON g.fingerprint=w.owner
                 WHERE w.slot=? AND g.owner=? AND w.public_key IS NOT NULL")
                .bind(slot).bind(key).fetch_optional(self.state.db()?).await?;
            let (port, id, token) = route.context("private worker unavailable")?;
            let mut backend = (**self).clone();
            backend.api = format!("http://127.0.0.1:{port}").parse()?;
            backend.node_id = Some(id);
            backend.token = token;
            return Ok(Some(Arc::new(backend)));
        }
        if let Some(pins) = self.pinned_workers() {
            ensure!(
                identity.as_ref().is_some_and(|id| pins.contains(id)),
                "existing guest belongs to a different worker than its configured pin"
            );
        }
        let Some(identity) = identity else {
            ensure!(slot == "primary", "assigned worker is missing");
            return Ok(Some(self.clone()));
        };
        let mut backend = (**self).clone();
        backend.api = api.context("missing worker URL")?.parse()?;
        backend.quota = self.quota_for_worker(&identity);
        backend.node_id = Some(identity);
        if let Some(token) = token {
            backend.token = token;
        }
        Ok(Some(Arc::new(backend)))
    }

    pub(super) async fn place(self: &Arc<Self>, key: &str, fingerprint: &str) -> Result<Arc<Self>> {
        // A tab worker is its own placement: no budgets, no worker probes.
        if self.tab.is_some() {
            return Ok(self.clone());
        }
        if let State::Remote(remote) = &self.state {
            let route: super::coordinator::Route =
                remote.call("place",serde_json::json!({"key":key,"fingerprint":fingerprint,"guest":self.quota["guest"]})).await?;
            let mut backend = (**self).clone();
            backend.api = route.api;
            backend.token = route.token;
            backend.node_id = route.node_id;
            backend.quota = route.quota;
            return Ok(Arc::new(backend));
        }
        self.place_local(key).await
    }
    pub(super) async fn place_local(self: &Arc<Self>, key: &str) -> Result<Arc<Self>> {
        if let Some(owner) = self.assigned(key).await? {
            return Ok(owner);
        }
        // A primary-only gateway can reserve immediately. In a cluster, reject
        // exhausted budgets before sending any capacity probes to the workers.
        if self.reserve_first_machine(key, &[]).await? {
            return self.assigned(key).await?.context("missing reserved worker");
        }
        let mut workers: Vec<(String, String, String, Option<String>)> =
            sqlx::query_as("SELECT slot,identity,api,token FROM ssh_workers")
                .fetch_all(self.state.db()?)
                .await?;
        if let Some(pins) = self.pinned_workers() {
            workers.retain(|(_, identity, _, _)| pins.contains(identity));
        }
        let mut probes = tokio::task::JoinSet::new();
        for (slot, identity, api, token) in workers {
            let node = super::relocation::Node {
                slot,
                identity,
                api,
                token,
            };
            let profile = self.clone();
            probes.spawn(async move {
                let result = node
                    .eligibility(&profile, profile.quota_for_worker(&node.identity), false)
                    .await;
                (node.slot, result)
            });
        }
        let mut shortage = super::relocation::Shortage::default();
        let mut eligible = Vec::new();
        while let Some(result) = probes.join_next().await {
            let (slot, availability) = result?;
            if availability == super::relocation::Availability::Ready {
                eligible.push(slot);
            }
            shortage.count(availability);
        }
        if self.reserve_first_machine(key, &eligible).await? {
            return self.assigned(key).await?.context("missing reserved worker");
        }
        bail!(shortage.message(self.quota["guest"].as_str().unwrap_or("the guest")))
    }

    pub(super) async fn reserve_first_machine(&self, key: &str, eligible: &[String]) -> Result<bool> {
        let mut tx = self.state.db()?.begin_with("BEGIN IMMEDIATE").await?;
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM ssh_placements WHERE fingerprint=?)")
                .bind(key)
                .fetch_one(&mut *tx)
                .await?;
        if exists {
            tx.commit().await?;
            return Ok(true);
        }
        let (total, recent, paused): (u32, u32, bool) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM ssh_placements),
                    (SELECT count(*) FROM ssh_registrations WHERE admitted_at > unixepoch()-3600), paused FROM ssh_registration_policy WHERE singleton=1",
        )
        .fetch_one(&mut *tx)
        .await?;
        ensure!(!paused, "resource limit reached: new registrations paused");
        ensure!(
            recent < self.new_machines_per_hour,
            "resource limit reached: new machine registrations per hour"
        );
        ensure!(
            total < self.max_registered_machines,
            "resource limit reached: registered machine limit"
        );

        let added = sqlx::query(RESERVE_PLACEMENT)
            .bind(key)
            .bind(self.pinned_workers().is_none())
            .bind(serde_json::to_string(eligible)?)
            .execute(&mut *tx)
            .await?
            .rows_affected()
            == 1;
        if added {
            sqlx::query("INSERT INTO ssh_registrations(fingerprint) VALUES(?)")
                .bind(key)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(added)
    }
}

const RESERVE_PLACEMENT: &str = "INSERT INTO ssh_placements(fingerprint,slot)
            SELECT ?,slot FROM (
                SELECT 'primary' AS slot, 1 AS weight WHERE ? AND NOT EXISTS(SELECT 1 FROM ssh_workers)
                UNION ALL SELECT w.slot, coalesce(weights.weight,1) FROM ssh_workers w
                LEFT JOIN ssh_worker_weights weights ON weights.slot=w.slot WHERE w.slot IN (SELECT value FROM json_each(?))
            ) AS candidate ORDER BY (SELECT count(*) FROM ssh_placements p WHERE p.slot=candidate.slot) * 1.0 / weight,slot LIMIT 1";

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn weighted_placement_only_counts_eligible_workers() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let state = State::open(&dir.path().join("gateway.sqlite")).await?;
        let db = state.db()?;
        for slot in ["mini", "ubuntu", "offline"] {
            sqlx::query("INSERT INTO ssh_workers(slot,identity,api) VALUES(?,?,?)")
                .bind(slot)
                .bind(slot)
                .bind(slot)
                .execute(db)
                .await?;
        }
        sqlx::query("INSERT INTO ssh_worker_weights VALUES('ubuntu',2),('offline',100)")
            .execute(db)
            .await?;
        for key in 0..12 {
            sqlx::query(RESERVE_PLACEMENT)
                .bind(key.to_string())
                .bind(false)
                .bind(r#"["mini","ubuntu"]"#)
                .execute(db)
                .await?;
        }
        let counts = sqlx::query_as::<_, (String, i64)>(
            "SELECT slot,count(*) FROM ssh_placements GROUP BY slot ORDER BY slot",
        )
        .fetch_all(db)
        .await?;
        assert_eq!(counts, vec![("mini".into(), 4), ("ubuntu".into(), 8)]);
        Ok(())
    }
}
