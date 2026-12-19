// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
mod disks;
mod private_workers;
mod shares;
mod sdk;
pub(super) mod tabs;
use super::Backend;
use axum::{
    Json, Router,
    extract::{Path, Query, State, WebSocketUpgrade, ws::Message},
    http::{HeaderMap, StatusCode as Code},
    response::{
        IntoResponse, Response, Sse,
        sse::{Event, KeepAlive},
    },
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use futures_util::{SinkExt, StreamExt, stream};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{convert::Infallible, future::Future, sync::Arc, time::Duration};
use tokio_tungstenite::tungstenite::{Message as Frame, client::IntoClientRequest};

type App = Arc<Backend>;
type Api<T> = Result<T, Code>;

pub(super) fn origin() -> Option<String> {
    let url = url::Url::parse(&std::env::var("UNKERNEL_WORKSPACE_ORIGIN").ok()?).ok()?;
    (url.scheme() == "https"
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| url.origin().ascii_serialization())
}
fn secret() -> String {
    format!(
        "{:032x}{:032x}",
        rand::random::<u128>(),
        rand::random::<u128>()
    )
}
fn hash(value: &str) -> Vec<u8> {
    Sha256::digest(value.as_bytes()).to_vec()
}
pub(super) async fn issue(b: &Backend, fp: &str) -> anyhow::Result<String> {
    let db = b.state.db()?;
    let origin = origin().ok_or_else(|| anyhow::anyhow!("dashboard is disabled"))?;
    let id = format!("{:032x}", rand::random::<u128>());
    let ticket = secret();
    let mut tx = db.begin().await?;
    sqlx::query("DELETE FROM ssh_workspaces WHERE expires<=unixepoch() AND NOT EXISTS (SELECT 1 FROM ssh_workspace_keys k WHERE k.workspace=ssh_workspaces.id AND k.valid_until>unixepoch())")
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO ssh_workspaces(id,fingerprint,ticket,expires) VALUES(?,?,?,unixepoch()+600)",
    )
    .bind(&id)
    .bind(fp)
    .bind(hash(&ticket))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(format!("{origin}/{id}#key={ticket}"))
}
fn db(b: &Backend) -> Api<&sqlx::SqlitePool> {
    b.state.db().map_err(|_| Code::SERVICE_UNAVAILABLE)
}
fn same_origin(h: &HeaderMap) -> Api<()> {
    if let Some(expected) = origin()
        && h.get("origin").and_then(|v| v.to_str().ok()) == Some(&expected)
    {
        Ok(())
    } else {
        Err(Code::FORBIDDEN)
    }
}
async fn exchange(State(b): State<App>, Path(id): Path<String>, h: HeaderMap) -> Api<Response> {
    same_origin(&h)?;
    let ticket = h
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or(Code::UNAUTHORIZED)?;
    // Legacy clients can redeem a ticket but only a key presented with the
    // original one-time ticket can authorize future renewals.
    let public_key = h
        .get("x-workspace-public-key")
        .map(|header| {
            let raw = URL_SAFE_NO_PAD
                .decode(header.as_bytes())
                .map_err(|_| Code::BAD_REQUEST)?;
            if raw.len() != 65 || raw[0] != 4 {
                return Err(Code::BAD_REQUEST);
            }
            Ok(raw)
        })
        .transpose()?;
    let token = secret();
    let mut tx = db(&b)?
        .begin()
        .await
        .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    let n=sqlx::query("UPDATE ssh_workspaces SET ticket=NULL,session=?,expires=unixepoch()+28800 WHERE id=? AND ticket=? AND expires>unixepoch()")
        .bind(hash(&token)).bind(&id).bind(hash(ticket)).execute(&mut *tx).await.map_err(|_|Code::SERVICE_UNAVAILABLE)?.rows_affected();
    if n != 1 {
        return Err(Code::UNAUTHORIZED);
    }
    if let Some(key) = public_key {
        sqlx::query("INSERT INTO ssh_workspace_keys(workspace,public_key,valid_until) VALUES(?,?,unixepoch()+2592000)")
            .bind(&id).bind(key).execute(&mut *tx).await.map_err(|_|Code::SERVICE_UNAVAILABLE)?;
    }
    tx.commit().await.map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    Ok(session_cookie(&id, &token))
}

fn session_cookie(id: &str, token: &str) -> Response {
    (Code::NO_CONTENT,[("set-cookie",format!("workspace={token}; Path=/v1/workspaces/{id}/; Secure; HttpOnly; SameSite=Strict; Max-Age=28800")),("cache-control","no-store".into())]).into_response()
}

async fn challenge(State(b): State<App>, Path(id): Path<String>, h: HeaderMap) -> Api<Response> {
    same_origin(&h)?;
    // Reuse a live challenge so another request cannot invalidate the
    // browser's outstanding proof. A successful renewal consumes it once.
    let nonce:String=sqlx::query_scalar("UPDATE ssh_workspace_keys SET
        challenge=CASE WHEN challenge_until>unixepoch() THEN challenge ELSE ? END,
        challenge_until=CASE WHEN challenge_until>unixepoch() THEN challenge_until ELSE unixepoch()+60 END
        WHERE workspace=? AND valid_until>unixepoch() RETURNING challenge")
        .bind(secret()).bind(&id).fetch_optional(db(&b)?).await.map_err(|_|Code::SERVICE_UNAVAILABLE)?.ok_or(Code::UNAUTHORIZED)?;
    Ok(([("cache-control", "no-store")], Json(nonce)).into_response())
}

#[derive(Deserialize)]
struct BrowserProof {
    nonce: String,
    signature: String,
}

async fn renew(
    State(b): State<App>,
    Path(id): Path<String>,
    h: HeaderMap,
    Json(proof): Json<BrowserProof>,
) -> Api<Response> {
    same_origin(&h)?;
    if proof.nonce.len() != 64 || proof.signature.len() != 86 {
        return Err(Code::UNAUTHORIZED);
    }
    let signature = URL_SAFE_NO_PAD
        .decode(proof.signature)
        .map_err(|_| Code::UNAUTHORIZED)?;
    let key:Vec<u8>=sqlx::query_scalar("SELECT public_key FROM ssh_workspace_keys WHERE workspace=? AND challenge=? AND challenge_until>unixepoch() AND valid_until>unixepoch()")
        .bind(&id).bind(&proof.nonce).fetch_optional(db(&b)?).await.map_err(|_|Code::SERVICE_UNAVAILABLE)?.ok_or(Code::UNAUTHORIZED)?;
    let message = format!("unkernel-workspace-refresh:v1:{id}:{}", proof.nonce);
    ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_FIXED, key)
        .verify(message.as_bytes(), &signature)
        .map_err(|_| Code::UNAUTHORIZED)?;
    let mut tx = db(&b)?
        .begin()
        .await
        .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    let n=sqlx::query("UPDATE ssh_workspace_keys SET challenge=NULL,challenge_until=NULL,valid_until=unixepoch()+2592000 WHERE workspace=? AND challenge=? AND challenge_until>unixepoch() AND valid_until>unixepoch()")
        .bind(&id).bind(proof.nonce).execute(&mut *tx).await.map_err(|_|Code::SERVICE_UNAVAILABLE)?.rows_affected();
    if n != 1 {
        return Err(Code::UNAUTHORIZED);
    }
    let token = secret();
    sqlx::query("UPDATE ssh_workspaces SET session=?,expires=unixepoch()+28800 WHERE id=?")
        .bind(hash(&token))
        .bind(&id)
        .execute(&mut *tx)
        .await
        .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    tx.commit().await.map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    Ok(session_cookie(&id, &token))
}

async fn session_status(
    State(b): State<App>,
    Path(id): Path<String>,
    h: HeaderMap,
) -> Api<Response> {
    let (owner, ttl) = owner(&b, &id, &h).await?;
    let digest = hex::decode(owner).map_err(|_| Code::INTERNAL_SERVER_ERROR)?;
    let fingerprint = format!(
        "SHA256:{}",
        base64::engine::general_purpose::STANDARD_NO_PAD.encode(digest)
    );
    Ok((
        [("cache-control", "no-store")],
        Json(json!({"expires_in": ttl, "fingerprint": fingerprint})),
    )
        .into_response())
}
async fn owner(b: &Backend, id: &str, h: &HeaderMap) -> Api<(String, u64)> {
    let token = h
        .get("cookie")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| {
            v.split(';')
                .find_map(|v| v.trim().strip_prefix("workspace="))
        })
        .ok_or(Code::UNAUTHORIZED)?;
    let (fp,ttl):(String,i64)=sqlx::query_as("SELECT fingerprint,expires-unixepoch() FROM ssh_workspaces WHERE id=? AND session=? AND expires>unixepoch()")
        .bind(id).bind(hash(token)).fetch_optional(db(b)?).await.map_err(|_|Code::SERVICE_UNAVAILABLE)?.ok_or(Code::UNAUTHORIZED)?;
    Ok((fp, ttl as u64))
}
// Legacy default guests use the fingerprint itself as their owner.
async fn accounts(b: &Backend, fp: &str) -> Api<Vec<(String, String)>> {
    sqlx::query_as("SELECT p.fingerprint,coalesce(g.guest,?) FROM ssh_placements p LEFT JOIN ssh_guest_owners g ON g.owner=p.fingerprint WHERE coalesce(g.fingerprint,p.fingerprint)=? ORDER BY 2")
        .bind(b.quota["guest"].as_str().unwrap_or("alpine")).bind(fp).fetch_all(db(b)?).await.map_err(|_|Code::SERVICE_UNAVAILABLE)
}
pub(super) async fn usage(b: App, key: String) -> Api<Value> {
    read_usage(b, key, Duration::from_secs(60)).await
}
async fn read_usage(b: App, key: String, timeout: Duration) -> Api<Value> {
    tokio::task::spawn_blocking(move || {
        let url = b
            .api
            .join(&format!("/v1/ssh-machines/{key}"))
            .map_err(|_| Code::BAD_GATEWAY)?;
        let mut r = b
            .http
            .get(url.as_str())
            .config().timeout_global(Some(timeout)).build()
            .header("Authorization", format!("Bearer {}", b.token))
            .call()
            .map_err(|_| Code::BAD_GATEWAY)?;
        if r.status().as_u16() == 404 {
            return Err(Code::NOT_FOUND);
        }
        if !r.status().is_success() {
            return Err(Code::BAD_GATEWAY);
        }
        r.body_mut().read_json().map_err(|_| Code::BAD_GATEWAY)
    })
    .await
    .map_err(|_| Code::BAD_GATEWAY)?
}
async fn worker_for(b: &App, key: &str, os: &str) -> Api<App> {
    let mut profile = (**b).clone();
    profile.quota["guest"] = json!(os);
    Arc::new(profile)
        .assigned(key)
        .await
        .map_err(|_| Code::SERVICE_UNAVAILABLE)?
        .ok_or(Code::NOT_FOUND)
}
struct Placement {
    key: String,
    os: String,
    name: Option<String>,
    login: Option<String>,
}

impl Placement {
    fn summary(&self, usage: &Value) -> Value {
        sandbox_summary(&self.key, &self.os, usage, self.name.as_deref(), self.login.as_deref())
    }

    async fn resolve(&self, b: &App) -> Option<Value> {
        let usage = match worker_for(b, &self.key, &self.os).await {
            Ok(worker) => read_usage(worker, self.key.clone(), Duration::from_secs(5)).await,
            Err(error) => Err(error),
        };
        match usage {
            Ok(v) if v["state"].is_string() => Some(self.summary(&v)),
            Ok(_) | Err(Code::NOT_FOUND) => None,
            Err(_) => Some(self.summary(&json!({"state":"unavailable"}))),
        }
    }
}

async fn placements(b: &App, fp: &str) -> Api<Vec<Placement>> {
    let rows: Vec<(String, String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT p.fingerprint,coalesce(g.guest,?),s.name,l.login FROM ssh_placements p
         LEFT JOIN ssh_guest_owners g ON g.owner=p.fingerprint
         LEFT JOIN ssh_sdk_sandboxes s ON s.owner=p.fingerprint AND s.fingerprint=?
         LEFT JOIN ssh_branch_logins l ON l.owner=g.owner
         WHERE coalesce(g.fingerprint,p.fingerprint)=? ORDER BY 2,p.fingerprint")
        .bind(b.quota["guest"].as_str().unwrap_or("alpine")).bind(fp).bind(fp)
        .fetch_all(db(b)?).await.map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    Ok(rows.into_iter().map(|(key, os, name, login)| Placement { key, os, name, login }).collect())
}
async fn inventory(b: &App, fp: &str) -> Api<Vec<Value>> {
    let entries = placements(b, fp).await?;
    Ok(stream::iter(entries).map(|entry| async move { entry.resolve(b).await }).buffered(12)
        .filter_map(|row| async move {row}).collect().await)
}
fn sandbox_summary(key: &str, os: &str, usage: &Value, name: Option<&str>, login: Option<&str>) -> Value {
    json!({
        "ssh_login": login, "key": key, "instance": usage["id"], "os": os, "state": usage["state"],
        "can_share": usage["can_share"].as_bool().unwrap_or(false), "can_branch": usage["can_branch"].as_bool().unwrap_or(false),
        "parent_id": usage["parent_id"], "name": name.map_or_else(|| usage["name"].clone(), |name| json!(name)), "sdk_name": name,
        "cpus": usage["cpus"].as_u64(), "memory_mib": usage["memory_mib"].as_u64(),
        "disk_node": usage["disk_node"], "disk_bytes": usage["disk_bytes"].as_u64(), "network": usage["network"]
    })
}
#[derive(Deserialize)]
struct UsageInterval {
    start: i64,
    end: i64,
}

async fn activity(
    State(b): State<App>,
    Path(id): Path<String>,
    h: HeaderMap,
    Query(range): Query<UsageInterval>,
) -> Api<Response> {
    let (fp, _) = owner(&b, &id, &h).await?;
    if range.start < 0 || range.end <= range.start || range.end - range.start > 366 * 86400 {
        return Err(Code::BAD_REQUEST);
    }
    let rows: Vec<(i64, i64, i64)> = sqlx::query_as(
        "SELECT timestamp / 86400, count(DISTINCT CASE WHEN event='authenticated' THEN connection END),
         count(DISTINCT CASE WHEN event='shell_opened' THEN machine_id END)
         FROM ssh_events WHERE fingerprint=? AND timestamp>=? AND timestamp<?
         AND event IN ('authenticated','shell_opened') GROUP BY 1 ORDER BY 1")
        .bind(&fp).bind(range.start).bind(range.end).fetch_all(db(&b)?).await.map_err(|_|Code::SERVICE_UNAVAILABLE)?;
    Ok(([("cache-control", "no-store")], Json(rows)).into_response())
}

#[derive(Default, Deserialize)]
struct ListOptions {
    #[serde(default)]
    preview: bool,
}
async fn list(State(b): State<App>, Path(id): Path<String>, h: HeaderMap, Query(options): Query<ListOptions>) -> Api<Response> {
    let (fp, _) = owner(&b, &id, &h).await?;
    let rows = if options.preview {
        placements(&b, &fp).await?.iter().map(|p| p.summary(&json!({"state":"checking"}))).collect()
    } else {
        inventory(&b, &fp).await?
    };
    Ok(( [("cache-control", "no-store")], Json(rows)).into_response())
}

async fn events(State(b): State<App>, Path(id): Path<String>, h: HeaderMap) -> Api<Response> {
    let (fp, ttl) = owner(&b, &id, &h).await?;
    let (updates, rx) = tokio::sync::watch::channel(None);
    tokio::spawn(async move {
        let poll = async {
            let mut previous = std::collections::HashMap::<String, Option<Value>>::new();
            loop {
                let Ok(entries) = placements(&b, &fp).await else { return };
                let mut rows: Vec<Option<Value>> = entries.iter().map(|entry| {
                    previous.remove(&entry.key).unwrap_or_else(|| Some(entry.summary(&json!({"state":"checking"}))))
                }).collect();
                let publish = |rows: &[Option<Value>]| {
                    let next = Some(rows.iter().flatten().cloned().collect::<Vec<_>>());
                    updates.send_if_modified(|last| {
                        if *last == next { return false; }
                        *last = next;
                        true
                    });
                };
                publish(&rows);
                let keys: Vec<_> = entries.iter().map(|entry| entry.key.clone()).collect();
                {
                    let mut completed = stream::iter(entries.into_iter().enumerate())
                        .map(|(index, entry)| { let b = &b; async move { (index, entry.resolve(b).await) } })
                        .buffer_unordered(24).ready_chunks(24);
                    while let Some(batch) = completed.next().await {
                        for (index, row) in batch { rows[index] = row; }
                        publish(&rows);
                    }
                }
                previous = keys.into_iter().zip(rows).collect();
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
        };
        tokio::select! { _ = updates.closed() => {}, _ = tokio::time::timeout(Duration::from_secs(ttl), poll) => {} }
    });
    let output = stream::unfold(rx, |mut rx| async move {
        rx.changed().await.ok()?;
        let event = Event::default().event("guests").json_data(rx.borrow_and_update().as_ref()?).ok()?;
        Some((Ok::<_, Infallible>(event), rx))
    });
    Ok(Sse::new(output).keep_alive(KeepAlive::default()).into_response())
}
async fn machine(b: &App, fp: &str, key: &str) -> Api<(App, Value)> {
    let (_, os) = accounts(b, fp)
        .await?
        .into_iter()
        .find(|(owner, _)| owner == key)
        .ok_or(Code::NOT_FOUND)?;
    let worker = worker_for(b, key, &os).await?;
    let current = usage(worker.clone(), key.to_owned()).await?;
    Ok((worker, current))
}
async fn claimed_id(worker: App, key: String) -> Api<String> {
    tokio::task::spawn_blocking(move || worker.claim(&key))
        .await
        .map_err(|_| Code::BAD_GATEWAY)?
        .map_err(|_| Code::CONFLICT)
}
async fn machine_id(worker: &App, key: &str, v: &Value) -> Api<String> {
    // Older workers return the canonical machine ID only on authenticated
    // account connect. Never accept a machine ID supplied by the browser.
    let id = match v["id"].as_str() {
        Some(id) => id.to_owned(),
        None if v["state"] == "running" => claimed_id(worker.clone(), key.to_owned()).await?,
        _ => return Err(Code::CONFLICT),
    };
    if id.len() != 64 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(Code::BAD_GATEWAY);
    }
    Ok(id)
}
async fn herder(
    State(b): State<App>,
    Path((id, key)): Path<(String, String)>,
    h: HeaderMap,
) -> Api<Response> {
    same_origin(&h)?;
    let (fp, _) = owner(&b, &id, &h).await?;
    let (worker, current) = machine(&b, &fp, &key).await?;
    if current["state"] != "running" {
        return Err(Code::CONFLICT);
    }
    let machine = machine_id(&worker, &key, &current).await?;
    let result: Value = tokio::task::spawn_blocking(move || {
        let url = worker
            .api
            .join(&format!("/v1/machines/{machine}/herder"))
            .map_err(|_| Code::BAD_GATEWAY)?;
        let mut response = worker
            .http
            .post(url.as_str())
            .config()
            .timeout_global(Some(Duration::from_secs(140)))
            .build()
            .header("Authorization", format!("Bearer {}", worker.token))
            .send_empty()
            .map_err(|_| Code::BAD_GATEWAY)?;
        if !response.status().is_success() {
            return Err(Code::from_u16(response.status().as_u16()).unwrap_or(Code::BAD_GATEWAY));
        }
        response
            .body_mut()
            .with_config()
            .limit(32768)
            .read_json()
            .map_err(|_| Code::BAD_GATEWAY)
    })
    .await
    .map_err(|_| Code::BAD_GATEWAY)??;
    Ok(([("cache-control", "no-store")], Json(result)).into_response())
}
async fn branch_sandbox(
    State(b): State<App>,
    Path((id, key, instance)): Path<(String, String, String)>,
    h: HeaderMap,
) -> Api<Code> {
    same_origin(&h)?;
    let (fp, _) = owner(&b, &id, &h).await?;
    let os = accounts(&b, &fp)
        .await?
        .into_iter()
        .find(|(k, _)| k == &key)
        .ok_or(Code::NOT_FOUND)?
        .1;
    let guard = b
        .state
        .sandbox_lock(&key)
        .await
        .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    let worker = worker_for(&b, &key, &os).await?;
    let current = usage(worker.clone(), key.clone()).await?;
    if current["id"].as_str() != Some(&instance)
        || current["can_branch"] != true
        || current["remaining_seconds"].as_i64().unwrap_or(0) <= 0
    {
        return Err(Code::CONFLICT);
    }
    let slot: String = sqlx::query_scalar("SELECT slot FROM ssh_placements WHERE fingerprint=?")
        .bind(&key)
        .fetch_one(db(&b)?)
        .await
        .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    let child = secret();
    let private = slot.starts_with("private-");
    if !private && !b
        .reserve_first_machine(&child, std::slice::from_ref(&slot))
        .await
        .map_err(|_| Code::FORBIDDEN)?
    {
        return Err(Code::CONFLICT);
    }
    // Finish recording the result even if the requesting browser disconnects.
    tokio::spawn(async move {
        let _guard = guard;
        let db = db(&b)?;
        let login = format!("branch-{}", b.state.rex_name(&child).await.map_err(|_| Code::SERVICE_UNAVAILABLE)?);
        let link: Result<(), sqlx::Error> = async {
            let mut tx = db.begin().await?;
            sqlx::query("INSERT INTO ssh_guest_owners(owner,fingerprint,guest) VALUES(?,?,?)")
                .bind(&child).bind(&fp).bind(os).execute(&mut *tx).await?;
            if private {
                private_workers::reserve(&mut tx, &b, &slot, &fp, &child).await?;
            }
            sqlx::query("INSERT INTO ssh_branch_logins(owner,login) VALUES(?,?)").bind(&child).bind(login).execute(&mut *tx).await?;
            tx.commit().await
        }.await;
        let result: Api<Code> = if link.is_ok() {
            let url = worker
                .api
                .join(&format!(
                    "/v1/ssh-machines/{key}/instances/{instance}/branches/{child}"
                ))
                .map_err(|_| Code::BAD_GATEWAY)?;
            tokio::task::spawn_blocking(move || {
                let response = worker
                    .http
                    .post(url.as_str())
                    .header("Authorization", format!("Bearer {}", worker.token))
                    .config()
                    .timeout_global(Some(Duration::from_secs(200)))
                    .build()
                    .send_empty()
                    .map_err(|_| Code::BAD_GATEWAY)?;
                Ok(Code::from_u16(response.status().as_u16()).unwrap_or(Code::BAD_GATEWAY))
            })
            .await
            .map_err(|_| Code::BAD_GATEWAY)?
        } else {
            Ok(Code::SERVICE_UNAVAILABLE)
        };
        // A transport error can follow a committed capture. Preserve its owner
        // and placement so the next inventory refresh can recover the child.
        let status: Code = result?;
        if status != Code::CREATED {
            let mut tx = db.begin().await.map_err(|_| Code::SERVICE_UNAVAILABLE)?;
            for query in [
                "DELETE FROM ssh_branch_logins WHERE owner=?",
                "DELETE FROM ssh_guest_owners WHERE owner=?",
                "DELETE FROM ssh_placements WHERE fingerprint=?",
            ] {
                sqlx::query(query)
                    .bind(&child)
                    .execute(&mut *tx)
                    .await
                    .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
            }
            tx.commit().await.map_err(|_| Code::SERVICE_UNAVAILABLE)?;
            return Err(status);
        }
        Ok(Code::CREATED)
    })
    .await
    .map_err(|_| Code::SERVICE_UNAVAILABLE)?
}
async fn remove_sandbox(
    State(b): State<App>,
    Path((id, key, instance)): Path<(String, String, String)>,
    h: HeaderMap,
) -> Api<Code> {
    same_origin(&h)?;
    let (fp, _) = owner(&b, &id, &h).await?;
    delete_guest(b, &fp, key, instance).await
}

async fn delete_guest(b: App, fp: &str, key: String, instance: String) -> Api<Code> {
    let fp = fp.to_owned();
    tokio::spawn(async move { delete_guest_inner(b, &fp, key, instance).await })
        .await
        .map_err(|_| Code::SERVICE_UNAVAILABLE)?
}

async fn delete_guest_inner(b: App, fp: &str, key: String, instance: String) -> Api<Code> {
    if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Code::NOT_FOUND);
    }
    let guard = b
        .state
        .sandbox_lock(&key)
        .await
        .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    let (worker, current) = machine(&b, fp, &key).await?;
    // Pin confirmation to this instance. A later SSH login can recreate the
    // sandbox under the same owner key while a dashboard tab is still open.
    if instance.len() != 64
        || !instance.bytes().all(|c| c.is_ascii_hexdigit())
        || current["id"].as_str() != Some(instance.as_str())
    {
        return Err(Code::CONFLICT);
    }
    let url = worker
        .api
        .join(&format!("/v1/machines/{instance}"))
        .map_err(|_| Code::BAD_GATEWAY)?;
    let branch = current["parent_id"].is_string();
    let sdk = sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM ssh_sdk_sandboxes WHERE owner=? AND fingerprint=?)")
        .bind(&key).bind(fp).fetch_one(db(&b)?).await.map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    let delete_url = if sdk { format!("{url}/purge") } else { url.to_string() };
    let _guard = tokio::task::spawn_blocking(move || {
        let auth = format!("Bearer {}", worker.token);
        if !sdk && matches!(current["state"].as_str(), Some("running" | "paused")) {
            let r = worker
                .http
                .post(format!("{url}/stop"))
                .header("Authorization", &auth)
                .send_empty()
                .map_err(|_| Code::BAD_GATEWAY)?;
            if !r.status().is_success() {
                return Err(Code::from_u16(r.status().as_u16()).unwrap_or(Code::BAD_GATEWAY));
            }
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            let r = worker
                .http
                .delete(&delete_url)
                .header("Authorization", &auth)
                .call()
                .map_err(|_| Code::BAD_GATEWAY)?;
            if r.status().is_success() {
                return Ok(guard);
            }
            if r.status().as_u16() != 409 || std::time::Instant::now() >= deadline {
                return Err(Code::from_u16(r.status().as_u16()).unwrap_or(Code::BAD_GATEWAY));
            }
            let mut status = worker
                .http
                .get(url.as_str())
                .header("Authorization", &auth)
                .call()
                .map_err(|_| Code::BAD_GATEWAY)?;
            let state: Value = status
                .body_mut()
                .read_json()
                .map_err(|_| Code::BAD_GATEWAY)?;
            if state["state"] != "stopping" && state["state"] != "exited" {
                return Err(Code::CONFLICT);
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    })
    .await
    .map_err(|_| Code::BAD_GATEWAY)??;
    if branch || sdk {
        let mut tx = db(&b)?.begin().await.map_err(|_| Code::SERVICE_UNAVAILABLE)?;
        sqlx::query("DELETE FROM ssh_sdk_sandboxes WHERE owner=? AND fingerprint=?").bind(&key).bind(fp).execute(&mut *tx).await.map_err(|_| Code::SERVICE_UNAVAILABLE)?;
        sqlx::query("DELETE FROM ssh_stopped_sandboxes WHERE owner=?").bind(&key).execute(&mut *tx).await.map_err(|_| Code::SERVICE_UNAVAILABLE)?;
        sqlx::query("DELETE FROM ssh_placements WHERE fingerprint=?").bind(&key).execute(&mut *tx).await.map_err(|_| Code::SERVICE_UNAVAILABLE)?;
        sqlx::query("DELETE FROM ssh_branch_logins WHERE owner=?").bind(&key).execute(&mut *tx).await.map_err(|_| Code::SERVICE_UNAVAILABLE)?;
        sqlx::query("DELETE FROM ssh_guest_owners WHERE owner=? AND fingerprint=?").bind(&key).bind(fp).execute(&mut *tx).await.map_err(|_| Code::SERVICE_UNAVAILABLE)?;
        tx.commit().await.map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    }
    Ok(Code::NO_CONTENT)
}
async fn action(
    State(b): State<App>,
    Path((id, key, op)): Path<(String, String, String)>,
    h: HeaderMap,
) -> Api<Code> {
    same_origin(&h)?;
    let (fp, _) = owner(&b, &id, &h).await?;
    guest_action(b, &fp, key, op).await
}

async fn guest_action(b: App, fp: &str, key: String, op: String) -> Api<Code> {
    if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Code::NOT_FOUND);
    }
    if !matches!(op.as_str(), "start" | "stop" | "restart") {
        return Err(Code::NOT_FOUND);
    }
    let guard = b.state.sandbox_lock(&key).await.map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    let (worker, current) = machine(&b, fp, &key).await?;
    if op != "stop" && current["remaining_seconds"].as_i64().unwrap_or(0) <= 0 {
        return Err(Code::FORBIDDEN);
    }
    if current["state"].is_null() {
        return Err(Code::NOT_FOUND);
    }
    tokio::spawn(async move {
        let _guard = guard;
        if op == "start" || (op == "restart" && current["state"] == "exited") {
            // SSH account connect applies the worker's capacity and relocation checks.
            claimed_id(worker, key.clone()).await?;
        } else {
            let url = worker
                .api
                .join(&format!(
                    "/v1/machines/{}/{op}",
                    machine_id(&worker, &key, &current).await?
                ))
                .map_err(|_| Code::BAD_GATEWAY)?;
            tokio::task::spawn_blocking(move || {
                let r = worker
                    .http
                    .post(url.as_str())
                    .header("Authorization", format!("Bearer {}", worker.token))
                    .send_empty()
                    .map_err(|_| Code::BAD_GATEWAY)?;
                if r.status().is_success() {
                    Ok(())
                } else {
                    Err(Code::from_u16(r.status().as_u16()).unwrap_or(Code::BAD_GATEWAY))
                }
            })
            .await
            .map_err(|_| Code::BAD_GATEWAY)??;
        }
        b.state.set_sandbox_stopped(&key, op == "stop").await.map_err(|_| Code::SERVICE_UNAVAILABLE)?;
        Ok(Code::NO_CONTENT)
    })
    .await
    .map_err(|_| Code::BAD_GATEWAY)?
}
// Worker event streams also include the entire worker inventory. Forward only
// monitor events for the machine resolved from the authenticated guest account.
fn monitor_samples(
    worker: App,
    id: String,
    tx: &tokio::sync::mpsc::Sender<String>,
) -> anyhow::Result<()> {
    use std::io::{BufRead, BufReader, Read};
    let url = worker.api.join(&format!("/v1/events?monitor={id}"))?;
    let mut response = worker
        .http
        .get(url.as_str())
        .header("Authorization", format!("Bearer {}", worker.token))
        .config()
        .timeout_global(Some(Duration::from_secs(600)))
        .timeout_recv_response(Some(Duration::from_secs(10)))
        .build()
        .call()?;
    anyhow::ensure!(response.status().is_success(), "worker monitor unavailable");
    let mut reader = BufReader::new(response.body_mut().as_reader());
    let mut line = String::new();
    let mut monitor = false;
    let mut data = String::new();
    const LIMIT: usize = 8 * 1024 * 1024;
    while !tx.is_closed() {
        line.clear();
        if reader
            .by_ref()
            .take(LIMIT as u64 + 1)
            .read_line(&mut line)?
            == 0
        {
            break;
        }
        anyhow::ensure!(line.len() <= LIMIT, "worker event too large");
        let field = line.trim_end_matches(['\r', '\n']);
        if field.is_empty() {
            if monitor && !data.is_empty() && tx.blocking_send(std::mem::take(&mut data)).is_err() {
                break;
            }
            monitor = false;
            data.clear();
        } else if let Some(value) = field.strip_prefix("event:") {
            monitor = value.trim_start() == "monitor";
        } else if monitor && let Some(value) = field.strip_prefix("data:") {
            anyhow::ensure!(
                data.len() + value.len() + 1 <= LIMIT,
                "monitor event too large"
            );
            if !data.is_empty() {
                data.push('\n');
            }
            data.push_str(value.strip_prefix(' ').unwrap_or(value));
        }
    }
    Ok(())
}
async fn monitor(
    State(b): State<App>,
    Path((id, key)): Path<(String, String)>,
    h: HeaderMap,
) -> Api<Response> {
    let (fp, ttl) = owner(&b, &id, &h).await?;
    let (worker, current) = machine(&b, &fp, &key).await?;
    if current["state"] != "running" {
        return Err(Code::CONFLICT);
    }
    let machine = machine_id(&worker, &key, &current).await?;
    let (tx, rx) = tokio::sync::mpsc::channel(1);
    tokio::task::spawn_blocking(move || {
        if monitor_samples(worker, machine, &tx).is_err() {
            let _ =
                tx.blocking_send(json!({"error":"The worker monitor disconnected."}).to_string());
        }
    });
    let until = tokio::time::Instant::now() + Duration::from_secs(ttl);
    let events = stream::unfold(rx, move |mut rx| async move {
        let data = tokio::time::timeout_at(until, rx.recv()).await.ok()??;
        Some((
            Ok::<_, Infallible>(Event::default().event("monitor").data(data)),
            rx,
        ))
    });
    Ok(Sse::new(events)
        .keep_alive(KeepAlive::default())
        .into_response())
}
#[derive(Deserialize)]
struct Size {
    rows: u16,
    cols: u16,
}
async fn terminal(
    State(b): State<App>,
    Path((id, key)): Path<(String, String)>,
    Query(size): Query<Size>,
    h: HeaderMap,
    ws: WebSocketUpgrade,
) -> Api<Response> {
    same_origin(&h)?;
    let (fp, ttl) = owner(&b, &id, &h).await?;
    relay_terminal(b, &fp, &key, size, ws, None, tokio::time::sleep(Duration::from_secs(ttl))).await
}

async fn relay_terminal(
    b: App, fp: &str, key: &str, size: Size, ws: WebSocketUpgrade,
    mode: Option<&str>,
    expiry: impl Future<Output = ()> + Send + 'static,
) -> Api<Response> {
    let (worker, current) = machine(&b, fp, key).await?;
    if current["state"] != "running" {
        return Err(Code::CONFLICT);
    }
    let mut url = worker
        .api
        .join(&format!(
            "/v1/machines/{}/terminals?rows={}&cols={}",
            machine_id(&worker, key, &current).await?,
            size.rows.clamp(1, 500),
            size.cols.clamp(1, 1000)
        ))
        .map_err(|_| Code::BAD_GATEWAY)?;
    if let Some(mode) = mode {
        url.query_pairs_mut().append_pair("mode", mode);
    }
    url.set_scheme(if url.scheme() == "https" { "wss" } else { "ws" })
        .map_err(|_| Code::BAD_GATEWAY)?;
    let mut req = url
        .as_str()
        .into_client_request()
        .map_err(|_| Code::BAD_GATEWAY)?;
    req.headers_mut().insert(
        "Authorization",
        format!("Bearer {}", worker.token)
            .parse()
            .map_err(|_| Code::BAD_GATEWAY)?,
    );
    let (mut upstream, _) = tokio::time::timeout(
        Duration::from_secs(15),
        tokio_tungstenite::connect_async(req),
    )
    .await
    .map_err(|_| Code::GATEWAY_TIMEOUT)?
    .map_err(|_| Code::BAD_GATEWAY)?;
    Ok(ws.protocols(["kwtty"]).max_message_size(65536).on_upgrade(move|mut browser|async move{
        let relay=async{
            loop{tokio::select!{
                msg=browser.next()=>match msg{
                    Some(Ok(Message::Binary(v)))=>upstream.send(Frame::Binary(v)).await.ok()?,
                    Some(Ok(Message::Text(v)))=>upstream.send(Frame::Text(v.to_string().into())).await.ok()?,
                    Some(Ok(Message::Close(frame))) => {
                        upstream.send(Frame::Close(frame.map(|frame| tokio_tungstenite::tungstenite::protocol::CloseFrame {
                            code: frame.code.into(), reason: frame.reason.to_string().into(),
                        }))).await.ok()?;
                        break;
                    }
                    Some(Ok(Message::Ping(_) | Message::Pong(_)))=>continue,_=>break,
                },
                msg=upstream.next()=>match msg{
                    Some(Ok(Frame::Binary(v)))=>browser.send(Message::Binary(v)).await.ok()?,
                    Some(Ok(Frame::Text(v)))=>browser.send(Message::Text(v.to_string().into())).await.ok()?,
                    Some(Ok(Frame::Close(frame))) => {
                        browser.send(Message::Close(frame.map(|frame| axum::extract::ws::CloseFrame {
                            code: frame.code.into(), reason: frame.reason.to_string().into(),
                        }))).await.ok()?;
                        break;
                    }
                    Some(Ok(Frame::Ping(_) | Frame::Pong(_)))=>continue,_=>break,
                }
            }}
            Some(())
        };
        let expired = tokio::select! { _ = expiry => true, _ = relay => false };
        if expired {
            let _ = browser.send(Message::Close(Some(axum::extract::ws::CloseFrame {
                code: 1008,
                reason: "Terminal authorization expired".into(),
            }))).await;
        }
    }))
}
pub(super) fn routes(b: App, profiles: super::Profiles) -> Router {
    Router::new()
        .route(
            "/v1/workspaces/{id}/session",
            get(session_status).post(exchange),
        )
        .route("/v1/workspaces/{id}/session/challenge", post(challenge))
        .route("/v1/workspaces/{id}/session/renew", post(renew))
        .merge(private_workers::routes())
        .merge(tabs::routes(&b))
        .merge(shares::routes())
        .merge(disks::routes())
        .merge(sdk::routes(profiles))
        .route("/v1/workspaces/{id}/guests", get(list))
        .route("/v1/workspaces/{id}/events", get(events))
        .route("/v1/workspaces/{id}/usage", get(activity))
        .route(
            "/v1/workspaces/{id}/guests/{key}/instances/{instance}/branch",
            post(branch_sandbox),
        )
        .route("/v1/workspaces/{id}/guests/{key}/herder", post(herder))
        .route(
            "/v1/workspaces/{id}/guests/{key}/instances/{instance}",
            axum::routing::delete(remove_sandbox),
        )
        .route("/v1/workspaces/{id}/guests/{key}/monitor", get(monitor))
        .route("/v1/workspaces/{id}/guests/{key}/terminal", get(terminal))
        .route("/v1/workspaces/{id}/guests/{key}/{op}", post(action))
        .with_state(b)
}
