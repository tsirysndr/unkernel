// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
//! Tab workers: a browser tab running the Debian unkernel registers here, opens
//! one WebSocket tunnel and serves its machine API over it. The gateway exposes
//! each live tab on a loopback port so SSH logins, Rex, Herdr and port forwards
//! treat it like any worker (native/examples/try/PROTOCOL.md).
//!
//! This module runs in the process serving the workspace API. The SSH listener
//! only reads `ssh_tabs` (`State::tab_route`), so both may be separate processes
//! sharing the gateway database.
mod proxy;
mod tunnel;

use super::*;
use crate::state::{TAB_ADJECTIVES, TAB_ANIMALS};
use anyhow::Context;
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};
use subtle::ConstantTimeEq;
use tunnel::Tunnel;

/// Registrations per IP refill once a minute, with room for shared networks.
// Previous buckets also counted restore attempts.
const REGISTRATION_SCOPE: &str = "try_new_ip_v3";
const REGISTRATION_INTERVAL: Duration = Duration::from_secs(60);
const REGISTRATION_BURST: u32 = 30;
pub(crate) const MAX_TABS: i64 = 20;
/// A registration that never opened its tunnel.
const TICKET_SECONDS: i64 = 120;
/// A tunnel that closed without a replacement.
const GRACE_SECONDS: i64 = 60;
const REAPER_INTERVAL: Duration = Duration::from_secs(10);
/// A restore link nobody used for 90 days.
const LINK_SECONDS: i64 = 90 * 86400;
const DEFAULT_KEY_URL: &str = "http://127.0.0.1:28448/key";
/// The enrollment service (native/examples/sandbox-tailnet/enroll-http.py).
const DEFAULT_ENROLL_URL: &str = "http://127.0.0.1:28449";
/// The Tailscale capability version the browser client speaks (js/core/tailscale/control.ts
/// CAPABILITY_VERSION); Headscale refuses GET /key for versions it no longer supports.
const CONTROL_CAPABILITY_VERSION: u32 = 130;

/// One registered tab with a bound proxy; lives from the first tunnel until the reaper
/// deletes its row.
pub(super) struct Tab {
    slot: String,
    tunnel: Mutex<Option<Arc<Tunnel>>>,
    proxy: Mutex<Option<proxy::Proxy>>,
}

impl Tab {
    fn tunnel(&self) -> Option<Arc<Tunnel>> {
        self.tunnel.lock().unwrap().clone().filter(|t| !t.is_closed())
    }
    fn port(&self) -> Option<u16> {
        self.proxy.lock().unwrap().as_ref().map(|p| p.port)
    }
    fn shutdown(&self) {
        if let Some(tunnel) = self.tunnel.lock().unwrap().take() {
            tunnel.close();
        }
        self.proxy.lock().unwrap().take();
    }
}

static TABS: OnceLock<Mutex<HashMap<String, Arc<Tab>>>> = OnceLock::new();
fn tabs() -> &'static Mutex<HashMap<String, Arc<Tab>>> {
    TABS.get_or_init(Default::default)
}

fn unavailable(e: sqlx::Error) -> Code {
    tracing::error!(error=%e, "tab worker database operation failed");
    Code::SERVICE_UNAVAILABLE
}

pub(crate) fn random_name() -> String {
    let adjective = TAB_ADJECTIVES[rand::random_range(0..TAB_ADJECTIVES.len())];
    let animal = TAB_ANIMALS[rand::random_range(0..TAB_ANIMALS.len())];
    format!("{adjective}-{animal}-{:02}", rand::random_range(0..100u8))
}

/// Whether an SSH username has the shape of a tab name. Only such names are
/// looked up, so ordinary logins never touch `ssh_tabs`.
pub(crate) fn is_name(candidate: &str) -> bool {
    let mut parts = candidate.split('-');
    let (Some(adjective), Some(animal), Some(digits), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    TAB_ADJECTIVES.contains(&adjective)
        && TAB_ANIMALS.contains(&animal)
        && digits.len() == 2
        && digits.bytes().all(|b| b.is_ascii_digit())
}

fn valid_slot(slot: &str) -> bool {
    slot.strip_prefix("tab-")
        .is_some_and(|hex| hex.len() == 32 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn client_ip(h: &HeaderMap) -> String {
    for name in ["x-real-ip", "x-forwarded-for"] {
        if let Some(value) = h.get(name).and_then(|v| v.to_str().ok())
            && let Some(first) = value.split(',').next().map(str::trim).filter(|s| !s.is_empty())
        {
            return first.to_ascii_lowercase();
        }
    }
    "local".into()
}

async fn control_public_key() -> Option<String> {
    static KEY: tokio::sync::OnceCell<String> = tokio::sync::OnceCell::const_new();
    KEY.get_or_try_init(|| async {
        tokio::task::spawn_blocking(|| -> anyhow::Result<String> {
            let base = std::env::var("UNKERNEL_TAILNET_KEY_URL").unwrap_or_else(|_| DEFAULT_KEY_URL.into());
            let mut response = crate::cluster::client().get(format!("{base}?v={CONTROL_CAPABILITY_VERSION}")).call()?;
            anyhow::ensure!(response.status().is_success(), "control key unavailable");
            let body: Value = response.body_mut().with_config().limit(4096).read_json()?;
            let key = ["publicKey", "legacyPublicKey"]
                .iter()
                .find_map(|field| body[field].as_str())
                .filter(|key| !key.is_empty() && key.len() <= 128)
                .context("control key missing from the Headscale response")?;
            Ok(key.to_owned())
        })
        .await?
    })
    .await
    .map_err(|error: anyhow::Error| tracing::warn!(%error, "tailnet control key unavailable"))
    .ok()
    .cloned()
}

fn valid_hex32(value: &str) -> bool {
    value.len() == 32 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The optional registration body: `{"restore": "<32 hex>"}` names an earlier
/// sandbox to keep its name, owner and machine ID. An empty body is a fresh registration.
fn parse_restore(body: &[u8]) -> Api<Option<String>> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(None);
    }
    let value: Value = serde_json::from_slice(body).map_err(|_| Code::BAD_REQUEST)?;
    match &value["restore"] {
        Value::Null => Ok(None),
        Value::String(link) if valid_hex32(link) => Ok(Some(link.to_ascii_lowercase())),
        _ => Err(Code::BAD_REQUEST),
    }
}

/// The identity a registration gets: a restored sandbox or a fresh one.
struct Identity {
    name: String,
    owner: String,
    instance: String,
    link: String,
}

async fn identity(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    restore: Option<String>,
    ip: &str,
) -> Api<Result<Identity, Response>> {
    if let Some(link) = restore {
        let link_hash = hex::encode(hash(&link));
        let row: Option<(String, String, String)> =
            sqlx::query_as("SELECT name,owner,instance FROM ssh_tab_links WHERE link_hash=?")
                .bind(&link_hash)
                .fetch_optional(&mut **tx)
                .await
                .map_err(unavailable)?;
        if let Some((name, owner, instance)) = row {
            // A pending registration holds the name too, until its ticket expires.
            let open: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM ssh_tabs WHERE name=?)")
                .bind(&name)
                .fetch_one(&mut **tx)
                .await
                .map_err(unavailable)?;
            if open {
                return Ok(Err((
                    Code::CONFLICT,
                    [("cache-control", "no-store")],
                    Json(json!({ "error": "that sandbox is still open" })),
                )
                    .into_response()));
            }
            sqlx::query("UPDATE ssh_tab_links SET last_seen=unixepoch() WHERE link_hash=?")
                .bind(&link_hash)
                .execute(&mut **tx)
                .await
                .map_err(unavailable)?;
            return Ok(Ok(Identity { name, owner, instance, link }));
        }
    }
    if let Some(limited) = charge_new_sandbox(tx, ip).await? {
        return Ok(Err(limited));
    }
    let mut name = None;
    for _ in 0..64 {
        let candidate = random_name();
        let taken: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM ssh_tabs WHERE name=?) OR EXISTS(SELECT 1 FROM ssh_tab_links WHERE name=?)",
        )
        .bind(&candidate)
        .bind(&candidate)
        .fetch_one(&mut **tx)
        .await
        .map_err(unavailable)?;
        if !taken {
            name = Some(candidate);
            break;
        }
    }
    let name = name.ok_or(Code::SERVICE_UNAVAILABLE)?;
    let (owner, instance) = (secret(), secret());
    let link = format!("{:032x}", rand::random::<u128>());
    sqlx::query("INSERT INTO ssh_tab_links(link_hash,name,owner,instance,created,last_seen) VALUES(?,?,?,?,unixepoch(),unixepoch())")
        .bind(hex::encode(hash(&link))).bind(&name).bind(&owner).bind(&instance)
        .execute(&mut **tx).await.map_err(unavailable)?;
    Ok(Ok(Identity { name, owner, instance, link }))
}

async fn charge_new_sandbox(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>, ip: &str) -> Api<Option<Response>> {
    let admitted = crate::State::admit_every(tx, REGISTRATION_SCOPE, ip, REGISTRATION_INTERVAL, REGISTRATION_BURST)
        .await
        .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    if !admitted {
        let wait_ms = sqlx::query_scalar::<_, i64>(
            "SELECT CAST(next_ms AS INTEGER)-CAST(unixepoch('subsec')*1000 AS INTEGER)
             FROM ssh_rate_limits WHERE scope=? AND subject=?",
        )
        .bind(REGISTRATION_SCOPE)
        .bind(ip)
        .fetch_optional(&mut **tx)
        .await
        .map_err(unavailable)?
        .unwrap_or_default()
            - i64::from(REGISTRATION_BURST - 1) * REGISTRATION_INTERVAL.as_millis() as i64;
        let retry_after = ((wait_ms.max(1) + 999) / 1000).to_string();
        return Ok(Some((
            Code::TOO_MANY_REQUESTS,
            [("retry-after", retry_after)],
            Json(json!({ "error": "Try Sandbox registration limit reached. Try again shortly." })),
        ).into_response()));
    }
    Ok(None)
}

async fn register(State(b): State<App>, h: HeaderMap, body: axum::body::Bytes) -> Api<Response> {
    let restore = parse_restore(&body)?;
    let origin = origin().ok_or(Code::SERVICE_UNAVAILABLE)?;
    let host = url::Url::parse(&origin)
        .ok()
        .and_then(|u| Some(format!("{}{}", u.host_str()?, u.port().map(|p| format!(":{p}")).unwrap_or_default())))
        .ok_or(Code::SERVICE_UNAVAILABLE)?;
    let slot = format!("tab-{:032x}", rand::random::<u128>());
    let (ticket, token) = (secret(), secret());
    let mut tx = db(&b)?.begin_with("BEGIN IMMEDIATE").await.map_err(unavailable)?;
    let live: i64 = sqlx::query_scalar("SELECT count(*) FROM ssh_tabs")
        .fetch_one(&mut *tx)
        .await
        .map_err(unavailable)?;
    if live >= MAX_TABS {
        return Err(Code::SERVICE_UNAVAILABLE);
    }

    let Identity { name, owner, instance, link } = match identity(&mut tx, restore.clone(), &client_ip(&h)).await? {
        Ok(identity) => identity,
        Err(response) if response.status() == Code::CONFLICT
            && h.get("prefer").and_then(|v| v.to_str().ok()) == Some("sandbox-status") => {
            return Ok(([("cache-control", "no-store")], Json(json!({"state": "busy"}))).into_response());
        }
        Err(response) => return Ok(response),
    };
    let restored = restore.as_deref() == Some(link.as_str());
    sqlx::query("INSERT INTO ssh_tabs(slot,name,owner,instance,ticket,token,port,created,last_seen,state) VALUES(?,?,?,?,?,?,NULL,unixepoch(),unixepoch(),'pending')")
        .bind(&slot).bind(&name).bind(&owner).bind(&instance).bind(hex::encode(hash(&ticket))).bind(&token)
        .execute(&mut *tx).await.map_err(unavailable)?;
    tx.commit().await.map_err(unavailable)?;
    tracing::info!(slot, name, restored, "tab worker registered");
    let key = control_public_key().await;
    Ok((
        Code::CREATED,
        [("cache-control", "no-store")],
        Json(json!({
            "slot": slot, "name": name, "owner": owner, "ticket": ticket, "token": token, "instance": instance,
            "link": link,
            "ssh": format!("ssh {name}@{host}"),
            "tunnel": format!("wss://{host}/v1/workspaces/try/{slot}/tunnel"),
            "tailnet": { "server": origin, "controlPublicKey": key },
        })),
    )
        .into_response())
}

#[derive(Deserialize)]
struct Ticket {
    ticket: String,
}

async fn tunnel(
    State(b): State<App>,
    Path(slot): Path<String>,
    Query(q): Query<Ticket>,
    ws: WebSocketUpgrade,
) -> Api<Response> {
    if !valid_slot(&slot) || q.ticket.len() != 64 || !q.ticket.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(Code::NOT_FOUND);
    }
    let pool = db(&b)?;
    let row: Option<(Option<String>, Option<u16>)> =
        sqlx::query_as("SELECT ticket,port FROM ssh_tabs WHERE slot=?")
            .bind(&slot)
            .fetch_optional(pool)
            .await
            .map_err(unavailable)?;
    let (stored, port) = row.ok_or(Code::NOT_FOUND)?;
    let presented = hex::encode(hash(&q.ticket));
    if !stored.is_some_and(|stored| bool::from(stored.as_bytes().ct_eq(presented.as_bytes()))) {
        return Err(Code::UNAUTHORIZED);
    }
    let tab = tabs()
        .lock()
        .unwrap()
        .entry(slot.clone())
        .or_insert_with(|| {
            Arc::new(Tab {
                slot: slot.clone(),
                tunnel: Default::default(),
                proxy: Default::default(),
            })
        })
        .clone();
    if tab.port().is_none() {
        let used: Vec<u16> = sqlx::query_scalar("SELECT port FROM ssh_tabs WHERE port IS NOT NULL")
            .fetch_all(pool)
            .await
            .map_err(unavailable)?;
        let proxy = proxy::bind(tab.clone(), port, &used).await.map_err(|error| {
            tracing::error!(%error, "tab proxy bind failed");
            Code::SERVICE_UNAVAILABLE
        })?;
        let port = {
            let mut slot_proxy = tab.proxy.lock().unwrap();
            slot_proxy.get_or_insert(proxy).port
        };
        sqlx::query("UPDATE ssh_tabs SET port=? WHERE slot=?")
            .bind(port)
            .bind(&slot)
            .execute(pool)
            .await
            .map_err(unavailable)?;
    }
    let pool = pool.clone();
    Ok(ws
        .max_message_size(4 * 1024 * 1024)
        .on_upgrade(move |socket| async move {
            let (tunnel, rx) = Tunnel::new();
            // A second connection replaces the first.
            if let Some(previous) = tab.tunnel.lock().unwrap().replace(tunnel.clone()) {
                previous.close();
            }
            let _ = sqlx::query("UPDATE ssh_tabs SET state='live',last_seen=unixepoch() WHERE slot=?")
                .bind(&tab.slot)
                .execute(&pool)
                .await;
            tracing::info!(slot=%tab.slot, "tab tunnel connected");
            let tab_closing = tunnel.clone().run(socket, rx).await;
            let last = {
                let mut current = tab.tunnel.lock().unwrap();
                let last = current.as_ref().is_some_and(|t| Arc::ptr_eq(t, &tunnel));
                if last {
                    current.take();
                }
                last
            };
            if last {
                let _ = sqlx::query("UPDATE ssh_tabs SET state='closed',last_seen=unixepoch()-? WHERE slot=? AND state='live'")
                    .bind(if tab_closing { GRACE_SECONDS } else { 0 })
                    .bind(&tab.slot)
                    .execute(&pool)
                    .await;
                tracing::info!(slot=%tab.slot, "tab tunnel closed");
            }
        }))
}

/// Asks the enrollment service to remove the tab's Headscale node. The tab's own
/// token authorizes the request, so its `ssh_tabs` row must still exist.
fn unenroll(owner: &str, instance: &str, token: &str) -> anyhow::Result<()> {
    let base = std::env::var("UNKERNEL_ENROLL_URL").unwrap_or_else(|_| DEFAULT_ENROLL_URL.into());
    let response = crate::cluster::client()
        .delete(format!("{base}/v1/sandbox-enroll/{owner}/{instance}"))
        .header("Authorization", format!("Bearer {token}"))
        .call()?;
    anyhow::ensure!(
        response.status().is_success(),
        "enrollment service answered HTTP {}",
        response.status()
    );
    Ok(())
}

async fn reap(pool: &sqlx::SqlitePool) -> Result<(), sqlx::Error> {
    // Release Headscale nodes while the rows still authorize the request. A
    // failure is logged; the tailnet prune timer catches up later.
    let dying: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT slot,owner,instance,token FROM ssh_tabs WHERE state='closed' AND port IS NOT NULL AND last_seen<=unixepoch()-?",
    )
    .bind(GRACE_SECONDS)
    .fetch_all(pool)
    .await?;
    let mut releases = tokio::task::JoinSet::new();
    for (slot, owner, instance, token) in dying {
        releases.spawn_blocking(move || (slot, unenroll(&owner, &instance, &token)));
    }
    while let Some(result) = releases.join_next().await {
        match result {
            Ok((slot, Ok(()))) => tracing::info!(slot, "tab tailnet node released"),
            Ok((slot, Err(error))) => tracing::warn!(slot, %error, "tab tailnet node not released"),
            Err(error) => tracing::warn!(%error, "tab tailnet release task failed"),
        }
    }
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query("DELETE FROM ssh_tab_links WHERE last_seen<=unixepoch()-?")
        .bind(LINK_SECONDS)
        .execute(&mut *tx)
        .await?;
    let mut dead: Vec<(String, String)> = sqlx::query_as(
        "DELETE FROM ssh_tabs WHERE state='pending' AND created<=unixepoch()-? RETURNING slot,owner",
    )
    .bind(TICKET_SECONDS)
    .fetch_all(&mut *tx)
    .await?;
    dead.extend(
        sqlx::query_as::<_, (String, String)>(
            "DELETE FROM ssh_tabs WHERE state='closed' AND last_seen<=unixepoch()-? RETURNING slot,owner",
        )
        .bind(GRACE_SECONDS)
        .fetch_all(&mut *tx)
        .await?,
    );
    for (_, owner) in &dead {
        sqlx::query("DELETE FROM ssh_placements WHERE fingerprint=?").bind(owner).execute(&mut *tx).await?;
        sqlx::query("DELETE FROM ssh_guest_owners WHERE owner=?").bind(owner).execute(&mut *tx).await?;
    }
    let live: Vec<String> = sqlx::query_scalar("SELECT slot FROM ssh_tabs").fetch_all(&mut *tx).await?;
    tx.commit().await?;
    let dropped: Vec<Arc<Tab>> = {
        let mut tabs = tabs().lock().unwrap();
        let mut dropped = Vec::new();
        tabs.retain(|slot, tab| {
            if live.contains(slot) {
                return true;
            }
            dropped.push(tab.clone());
            false
        });
        dropped
    };
    for tab in dropped {
        tracing::info!(slot=%tab.slot, "tab worker removed");
        tab.shutdown();
    }
    Ok(())
}

async fn reaper(b: App) {
    let Ok(pool) = b.state.db() else { return };
    // Tunnels never survive a restart; give their tabs the grace period to reconnect.
    let _ = sqlx::query("UPDATE ssh_tabs SET state='closed',last_seen=unixepoch() WHERE state='live'")
        .execute(pool)
        .await;
    let mut interval = tokio::time::interval(REAPER_INTERVAL);
    loop {
        interval.tick().await;
        if let Err(error) = reap(pool).await {
            tracing::error!(%error, "tab worker cleanup failed");
        }
    }
}

pub(super) fn routes(b: &App) -> Router<App> {
    if b.state.db().is_ok() {
        tokio::spawn(reaper(b.clone()));
    }
    Router::new()
        .route("/v1/workspaces/try", post(register))
        .route("/v1/workspaces/try/{slot}/tunnel", get(tunnel))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_names_validate_and_others_do_not() {
        for _ in 0..200 {
            let name = random_name();
            assert!(is_name(&name), "{name}");
            let digits = name.rsplit('-').next().unwrap();
            assert_eq!(digits.len(), 2);
        }
        assert!(is_name("amber-otter-42"));
        assert!(!is_name("amber-otter-4"));
        assert!(!is_name("amber-otter-420"));
        assert!(!is_name("amber-otter"));
        assert!(!is_name("ui"));
        assert!(!is_name("debian"));
        assert!(!is_name("branch-amber-otter"));
        assert!(!is_name("amber-amber-badger"));
        assert!(!is_name("Amber-otter-42"));
        assert!(!is_name("amber-otter-42-"));
    }

    #[test]
    fn restore_bodies_are_optional_and_strict() {
        assert_eq!(parse_restore(b"").unwrap(), None);
        assert_eq!(parse_restore(b"  \n").unwrap(), None);
        assert_eq!(parse_restore(b"{}").unwrap(), None);
        assert_eq!(parse_restore(br#"{"restore":null}"#).unwrap(), None);
        let link = format!("{:032X}", 0xabcu128);
        assert_eq!(
            parse_restore(format!(r#"{{"restore":"{link}"}}"#).as_bytes()).unwrap(),
            Some(link.to_ascii_lowercase())
        );
        assert_eq!(parse_restore(br#"{"restore":"abc"}"#), Err(Code::BAD_REQUEST));
        assert_eq!(parse_restore(br#"{"restore":12}"#), Err(Code::BAD_REQUEST));
        assert_eq!(parse_restore(b"not json"), Err(Code::BAD_REQUEST));
        assert!(valid_hex32(&format!("{:032x}", 1u128)));
        assert!(!valid_hex32(&format!("{:064x}", 1u128)));
    }

    #[tokio::test]
    async fn restored_registrations_keep_their_identity_and_refuse_open_tabs() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let state = crate::State::open(&dir.path().join("gateway.sqlite")).await?;
        let pool = state.db()?;
        let mut tx = pool.begin().await?;
        let fresh = identity(&mut tx, None, "test-ip").await.unwrap().ok().unwrap();
        // An unknown link is a fresh registration with a new link.
        let other = identity(&mut tx, Some(format!("{:032x}", 5u128)), "test-ip").await.unwrap().ok().unwrap();
        assert_ne!(fresh.name, other.name);
        assert_ne!(fresh.link, other.link);
        // A known link reuses name, owner and instance while its tab is closed.
        let restored = identity(&mut tx, Some(fresh.link.clone()), "test-ip").await.unwrap().ok().unwrap();
        assert_eq!(
            (&restored.name, &restored.owner, &restored.instance, &restored.link),
            (&fresh.name, &fresh.owner, &fresh.instance, &fresh.link)
        );
        sqlx::query("INSERT INTO ssh_tabs(slot,name,owner,instance,ticket,token,port,created,last_seen,state) VALUES('tab-x',?,?,?,NULL,'t',NULL,unixepoch(),unixepoch(),'live')")
            .bind(&fresh.name).bind(&fresh.owner).bind(&fresh.instance).execute(&mut *tx).await?;
        let conflict = identity(&mut tx, Some(fresh.link.clone()), "test-ip").await.unwrap().err().unwrap();
        assert_eq!(conflict.status(), Code::CONFLICT);
        // Fresh names never collide with a name a link holds.
        let links: i64 = sqlx::query_scalar("SELECT count(*) FROM ssh_tab_links").fetch_one(&mut *tx).await?;
        assert_eq!(links, 2);
        for _ in 2..REGISTRATION_BURST {
            let next = identity(&mut tx, None, "test-ip").await.unwrap().ok().unwrap();
            assert_ne!(next.name, fresh.name);
        }
        for link in [None, Some(format!("{:032x}", 6u128))] {
            let limited = identity(&mut tx, link, "test-ip").await.unwrap().err().unwrap();
            assert_eq!(limited.status(), Code::TOO_MANY_REQUESTS);
            assert!(limited.headers().contains_key("retry-after"));
        }
        let busy = identity(&mut tx, Some(fresh.link.clone()), "test-ip").await.unwrap().err().unwrap();
        assert_eq!(busy.status(), Code::CONFLICT);
        let reopened = identity(&mut tx, Some(other.link.clone()), "test-ip").await.unwrap().ok().unwrap();
        assert_eq!(reopened.instance, other.instance);
        tx.commit().await?;
        Ok(())
    }

    #[test]
    fn slots_and_client_addresses_are_checked() {
        assert!(valid_slot(&format!("tab-{:032x}", 7u128)));
        assert!(!valid_slot("tab-xyz"));
        assert!(!valid_slot(&format!("private-{:032x}", 7u128)));
        let mut h = HeaderMap::new();
        assert_eq!(client_ip(&h), "local");
        h.insert("x-forwarded-for", "203.0.113.9, 10.0.0.1".parse().unwrap());
        assert_eq!(client_ip(&h), "203.0.113.9");
        h.insert("x-real-ip", "2001:DB8::1".parse().unwrap());
        assert_eq!(client_ip(&h), "2001:db8::1");
    }
}
