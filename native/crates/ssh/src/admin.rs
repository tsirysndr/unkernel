// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use super::{Backend, coordinator::auth};
use anyhow::{Result, ensure};
use axum::{
    Json, Router,
    extract::{Query, State},
    http::StatusCode,
    middleware,
    response::{IntoResponse, Redirect},
    routing::{get, put},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::Row;
use std::{net::SocketAddr, sync::Arc};

#[derive(Clone, Deserialize, Default)]
struct Filter {
    #[serde(default)]
    fingerprint: String,
}
#[derive(Deserialize)]
struct Policy {
    paused: bool,
}

fn internal(e: sqlx::Error) -> StatusCode {
    tracing::error!(error=%e, "cluster dashboard database operation failed");
    StatusCode::INTERNAL_SERVER_ERROR
}

async fn snapshot(
    State(b): State<Arc<Backend>>,
    Query(filter): Query<Filter>,
    axum::Extension(reports): axum::Extension<super::admin_resources::Reports>,
) -> Result<impl IntoResponse, StatusCode> {
    Ok((
        [("cache-control", "no-store")],
        Json(read_snapshot(&b, &filter, &reports.subscribe()).await?),
    ))
}

async fn cluster_events(
    State(b): State<Arc<Backend>>,
    Query(filter): Query<Filter>,
    axum::Extension(reports): axum::Extension<super::admin_resources::Reports>,
) -> Result<impl IntoResponse, StatusCode> {
    use axum::response::sse::{Event, KeepAlive, Sse};
    let reports = reports.subscribe();
    let first = read_snapshot(&b, &filter, &reports).await?;
    let stream = futures_util::stream::unfold(
        (b, filter, reports, None, Some(first)),
        |(b, filter, reports, mut previous, mut initial)| async move {
            loop {
                let data = if let Some(first) = initial.take() {
                    first
                } else {
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                    read_snapshot(&b, &filter, &reports).await.ok()?
                };
                if previous.as_ref() != Some(&data) {
                    let event = Event::default().event("cluster").data(data.to_string());
                    previous = Some(data);
                    return Some((
                        Ok::<_, std::convert::Infallible>(event),
                        (b, filter, reports, previous, initial),
                    ));
                }
            }
        },
    );
    Ok((
        [("x-accel-buffering", "no")],
        Sse::new(stream).keep_alive(KeepAlive::default()),
    ))
}
async fn read_snapshot(
    b: &Backend,
    filter: &Filter,
    reports: &tokio::sync::watch::Receiver<std::collections::HashMap<String, Value>>,
) -> Result<Value, StatusCode> {
    if filter.fingerprint.len() > 64 || !filter.fingerprint.bytes().all(|v| v.is_ascii_hexdigit()) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let prefix = format!("{}%", filter.fingerprint.to_ascii_lowercase());
    let db = b
        .state
        .db()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut tx = db.begin().await.map_err(internal)?;
    let (registered, recent, paused): (i64, i64, bool) = sqlx::query_as(
        "SELECT
        (SELECT count(*) FROM ssh_placements),
        (SELECT count(*) FROM ssh_registrations WHERE admitted_at > unixepoch()-3600),
        paused FROM ssh_registration_policy WHERE singleton=1",
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(internal)?;
    let workers = sqlx::query(
        "SELECT w.slot, identity, coalesce(weights.weight,1) AS weight, (SELECT count(*) FROM ssh_placements p WHERE p.slot=w.slot) AS assigned
         FROM (SELECT slot, identity FROM ssh_workers UNION ALL
               SELECT 'primary', NULL WHERE NOT EXISTS(SELECT 1 FROM ssh_workers)) w LEFT JOIN ssh_worker_weights weights ON weights.slot=w.slot ORDER BY w.slot",
    )
    .fetch_all(&mut *tx)
    .await.map_err(internal)?
    .iter()
    .map(|r| json!({
        "slot": r.get::<String,_>("slot"),
        "report": reports.borrow().get(r.get::<&str,_>("slot")).map(|v|json!({"capacity":v["capacity"], "checked":v["checked"]})),
        "identity": r.get::<Option<String>,_>("identity"),
        "weight": r.get::<i64,_>("weight"),
        "assigned": r.get::<i64,_>("assigned")
    })).collect::<Vec<Value>>();
    let owners = sqlx::query_as::<_, (String, String, String, Option<String>)>(
        "SELECT p.fingerprint,p.slot,coalesce(g.fingerprint,p.fingerprint),g.guest
         FROM ssh_placements p LEFT JOIN ssh_guest_owners g ON g.owner=p.fingerprint",
    )
    .fetch_all(&mut *tx)
    .await
    .map_err(internal)?;
    let mut clients = std::collections::BTreeMap::<String, Vec<Value>>::new();
    let mut complete = true;
    {
        let readings = reports.borrow();
        let owners: std::collections::HashMap<_, _> = owners
            .into_iter()
            .map(|(owner, slot, fp, guest)| ((slot, owner), (fp, guest)))
            .collect();
        for worker in &workers {
            let slot = worker["slot"].as_str().unwrap_or_default();
            let Some(accounts) = readings.get(slot).and_then(|v| v["accounts"].as_object()) else {
                complete = false;
                continue;
            };
            for (owner, state) in accounts {
                if let Some((fp, guest)) = owners.get(&(slot.to_owned(), owner.clone())) {
                    clients.entry(fp.clone()).or_default().push(json!({
                        "os":guest.as_deref().or(b.quota["guest"].as_str()), "state":state, "worker":slot
                    }));
                } else {
                    complete = false;
                }
            }
        }
    }
    let placements = sqlx::query(
        "SELECT coalesce(g.fingerprint,p.fingerprint) AS fingerprint,p.slot,r.admitted_at,g.guest FROM ssh_placements p LEFT JOIN ssh_guest_owners g ON g.owner=p.fingerprint
         LEFT JOIN ssh_registrations r USING(fingerprint) WHERE coalesce(g.fingerprint,p.fingerprint) LIKE ?
         ORDER BY r.admitted_at DESC,p.fingerprint LIMIT 100",
    )
    .bind(&prefix)
    .fetch_all(&mut *tx)
    .await
    .map_err(internal)?
    .iter()
    .map(|r| {
        json!({
            "fingerprint": r.get::<String,_>("fingerprint"),
            "slot": r.get::<String,_>("slot"),
            "guest": r.get::<Option<String>,_>("guest"),
        "admitted_at": r.get::<Option<i64>,_>("admitted_at")
        })
    })
    .collect::<Vec<Value>>();
    let minute: i64 = sqlx::query_scalar("SELECT unixepoch()/60")
        .fetch_one(&mut *tx)
        .await
        .map_err(internal)?;
    let buckets = sqlx::query_as::<_, (i64, i64, i64, i64)>(
        "SELECT timestamp/60, sum(event='connected'), sum(event='shell_opened'),
         sum(event IN ('quota_refused','rate_limited','shell_failed'))
         FROM ssh_events WHERE timestamp >= ? AND timestamp < ? GROUP BY timestamp/60 ORDER BY 1",
    )
    .bind((minute - 29) * 60)
    .bind((minute + 1) * 60)
    .fetch_all(&mut *tx)
    .await
    .map_err(internal)?;
    let mut activity = vec![[0i64; 3]; 30];
    for (at, connections, shells, refusals) in buckets {
        activity[(at - (minute - 29)) as usize] = [connections, shells, refusals];
    }
    let events = sqlx::query(
        "SELECT id,timestamp,event,fingerprint,reason FROM ssh_events
         WHERE ?='%' OR fingerprint LIKE ? ORDER BY id DESC LIMIT 100",
    )
    .bind(&prefix)
    .bind(&prefix)
    .fetch_all(&mut *tx)
    .await
    .map_err(internal)?
    .iter()
    .map(|r| {
        json!({
            "id": r.get::<i64,_>("id"),
            "timestamp": r.get::<i64,_>("timestamp"),
            "event": r.get::<String,_>("event"),
            "fingerprint": r.get::<Option<String>,_>("fingerprint"),
            "reason": r.get::<Option<String>,_>("reason")
        })
    })
    .collect::<Vec<Value>>();
    tx.commit().await.map_err(internal)?;
    Ok(json!({
        "registered":registered,"recent":recent,"paused":paused,"max_registered":b.max_registered_machines,
        "activity":activity,"minute":minute,"clients":clients,"inventory_complete":complete,"hourly_limit":b.new_machines_per_hour,"workers":workers,"placements":placements,"events":events
    }))
}

async fn policy(
    State(b): State<Arc<Backend>>,
    Json(policy): Json<Policy>,
) -> Result<StatusCode, StatusCode> {
    sqlx::query("UPDATE ssh_registration_policy SET paused=? WHERE singleton=1")
        .bind(policy.paused)
        .execute(
            b.state
                .db()
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?,
        )
        .await
        .map_err(internal)?;
    tracing::info!(
        paused = policy.paused,
        "updated cluster registration policy"
    );
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn listen(addr: SocketAddr, b: Arc<Backend>, profiles: super::Profiles) -> Result<()> {
    let supplied = std::env::var("UNKERNEL_ADMIN_TOKEN").ok();
    let token = supplied.clone().unwrap_or_else(|| {
        format!(
            "{:032x}{:032x}",
            rand::random::<u128>(),
            rand::random::<u128>()
        )
    });
    ensure!(
        !token.is_empty() && token.bytes().all(|v| v.is_ascii_graphic()),
        "invalid admin token"
    );
    ensure!(
        token != b.token && Some(&token) != std::env::var("UNKERNEL_CLUSTER_TOKEN").ok().as_ref(),
        "use a distinct admin token"
    );
    let hash: [u8; 32] = Sha256::digest(token.as_bytes()).into();
    let app = Router::new()
        .route("/v1/admin/cluster", get(snapshot))
        .route("/v1/admin/events", get(cluster_events))
        .route("/v1/admin/registrations", put(policy))
        .layer(axum::Extension(super::admin_resources::reports(b.clone())))
        .layer(axum::extract::DefaultBodyLimit::max(1024))
        .layer(middleware::from_fn_with_state(hash, auth))
        .with_state(b.clone())
        .merge(super::workspace::routes(b, profiles))
        .merge(unkernel_ui::routes("/cluster"))
        .route("/", get(|| async { Redirect::temporary("/cluster") }));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    if supplied.is_none() {
        eprintln!("Generated cluster admin token: {token}");
    }
    eprintln!(
        "Cluster dashboard listening on http://{}/cluster",
        listener.local_addr()?
    );
    tokio::spawn(async move {
        if let Err(error) = axum::serve(listener, app).await {
            tracing::error!(%error,"cluster dashboard stopped");
        }
    });
    Ok(())
}
