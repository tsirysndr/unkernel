// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use super::Backend;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::sync::watch;

#[derive(Serialize, Deserialize)]
struct Capacity {
    cpus: u64,
    memory_bytes: u64,
    disk_bytes: u64,
}
#[derive(Deserialize)]
struct Node {
    id: String,
    keys: Vec<String>,
}

#[derive(Deserialize)]
struct Usage {
    state: Option<String>,
}

fn probe<T: serde::de::DeserializeOwned>(
    agent: &ureq::Agent,
    url: &str,
    path: &str,
    token: &str,
) -> anyhow::Result<T> {
    let endpoint = url::Url::parse(url)?.join(path)?;
    Ok(agent
        .get(endpoint.as_str())
        .header("Authorization", format!("Bearer {token}"))
        .call()?
        .body_mut()
        .read_json()?)
}

fn accounts(
    agent: &ureq::Agent,
    url: &str,
    token: &str,
    identity: Option<&str>,
) -> anyhow::Result<HashMap<String, Option<String>>> {
    let node: Node = probe(agent, url, "/v1/ssh-node", token)?;
    anyhow::ensure!(
        identity.is_none_or(|id| id == node.id),
        "worker identity mismatch"
    );
    let mut states = HashMap::new();
    for key in node.keys {
        anyhow::ensure!(
            key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid account ID"
        );
        let usage: Usage = probe(agent, url, &format!("/v1/ssh-machines/{key}"), token)?;
        states.insert(key, usage.state);
    }
    Ok(states)
}

pub(super) type Reports = watch::Sender<HashMap<String, Value>>;

// Share one bounded round of read-only worker probes among all admin streams.
pub(super) fn reports(b: Arc<Backend>) -> Reports {
    let (tx, _) = watch::channel(HashMap::new());
    let sender = tx.clone();
    tokio::spawn(async move {
        let agent = super::cluster::client();
        loop {
            if sender.receiver_count() > 0
                && let Ok(db) = b.state.db()
            {
                let nodes = sqlx::query_as::<_, (String, String, Option<String>, Option<String>)>(
                    "SELECT slot,api,token,identity FROM ssh_workers",
                )
                .fetch_all(db)
                .await;
                if let Ok(mut nodes) = nodes {
                    if nodes.is_empty() {
                        nodes.push(("primary".into(), b.api.to_string(), None, None));
                    }
                    let mut probes = tokio::task::JoinSet::new();
                    while !nodes.is_empty() || !probes.is_empty() {
                        while probes.len() < 8
                            && let Some((slot, url, key, identity)) = nodes.pop()
                        {
                            let token = key.unwrap_or_else(|| b.token.clone());
                            let client = agent.clone();
                            probes.spawn_blocking(move || {
                                let report = probe::<Capacity>(
                                    &client,
                                    &url,
                                    "/v1/ssh-node/resources",
                                    &token,
                                )
                                .ok();
                                let states =
                                    accounts(&client, &url, &token, identity.as_deref()).ok();
                                let at = std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .unwrap_or_default()
                                    .as_secs();
                                (
                                    slot,
                                    json!({"capacity":report,"checked":at,"accounts":states}),
                                )
                            });
                        }
                        if let Some(Ok((key, value))) = probes.join_next().await {
                            sender.send_modify(|reports| {
                                reports.insert(key, value);
                            });
                        }
                    }
                }
                tokio::time::sleep(Duration::from_secs(8)).await;
            } else {
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    });
    tx
}
