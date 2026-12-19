// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use super::*;
use clap::ValueEnum;

fn unavailable(_: sqlx::Error) -> Code {
    Code::SERVICE_UNAVAILABLE
}

pub(super) async fn reserve(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    b: &Backend,
    slot: &str,
    fp: &str,
    key: &str,
) -> Result<(), sqlx::Error> {
    let rows = sqlx::query(
        "INSERT INTO ssh_placements(fingerprint,slot)
        SELECT ?,slot FROM ssh_private_workers w JOIN ssh_guest_owners g ON g.fingerprint=w.owner
        WHERE w.slot=? AND w.owner=? AND g.owner=? AND w.public_key IS NOT NULL
        AND (SELECT paused FROM ssh_registration_policy WHERE singleton=1)=0
        AND (SELECT count(*) FROM ssh_placements)<?
        AND (SELECT count(*) FROM ssh_registrations WHERE admitted_at>unixepoch()-3600)<?",
    )
    .bind(key)
    .bind(slot)
    .bind(fp)
    .bind(key)
    .bind(b.max_registered_machines)
    .bind(b.new_machines_per_hour)
    .execute(&mut **tx)
    .await?;
    if rows.rows_affected() != 1 {
        return Err(sqlx::Error::RowNotFound);
    }
    sqlx::query("INSERT INTO ssh_registrations(fingerprint) VALUES(?) ON CONFLICT(fingerprint) DO UPDATE SET admitted_at=unixepoch()")
        .bind(key).execute(&mut **tx).await?;
    Ok(())
}

async fn workers(State(b): State<App>, Path(id): Path<String>, h: HeaderMap) -> Api<Json<Value>> {
    let (fp, _) = owner(&b, &id, &h).await?;
    let rows:Vec<(String,String,bool,bool)> = sqlx::query_as("SELECT slot,name,public_key IS NOT NULL,slot IN (SELECT slot FROM ssh_storage_only) FROM ssh_private_workers WHERE owner=? AND (public_key IS NOT NULL OR expires>unixepoch()) ORDER BY name")
        .bind(fp).fetch_all(db(&b)?).await.map_err(unavailable)?;
    Ok(Json(json!(
        rows.into_iter()
            .map(|(slot, name, enrolled, storage)| json!({ "slot":slot,"name":name,"enrolled":enrolled,"storage_only":storage }))
            .collect::<Vec<_>>()
    )))
}

#[derive(Deserialize, serde::Serialize)]
struct WorkerResources {
    cpus: u64,
    memory_bytes: u64,
    disk_bytes: u64,
    #[serde(default)]
    cpu_overcommit: bool,
}

async fn resources(
    State(b): State<App>,
    Path((id, slot)): Path<(String, String)>,
    h: HeaderMap,
) -> Api<Json<WorkerResources>> {
    let (fp, _) = owner(&b, &id, &h).await?;
    let (port, token): (u16, String) = sqlx::query_as(
        "SELECT port,token FROM ssh_private_workers WHERE owner=? AND slot=? AND public_key IS NOT NULL",
    )
    .bind(fp)
    .bind(slot)
    .fetch_optional(db(&b)?)
    .await
    .map_err(unavailable)?
    .ok_or(Code::NOT_FOUND)?;
    let report = tokio::task::spawn_blocking(move || -> anyhow::Result<WorkerResources> {
        let mut response = super::super::cluster::client()
            .get(format!("http://127.0.0.1:{port}/v1/ssh-node/resources"))
            .header("Authorization", format!("Bearer {token}"))
            .call()?;
        Ok(response.body_mut().with_config().limit(4096).read_json()?)
    })
    .await
    .map_err(|_| Code::SERVICE_UNAVAILABLE)?
    .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    Ok(Json(report))
}

#[derive(Deserialize)]
struct NewWorker {
    name: String,
}
async fn register(
    State(b): State<App>,
    Path(id): Path<String>,
    h: HeaderMap,
    Json(input): Json<NewWorker>,
) -> Api<Response> {
    same_origin(&h)?;
    let (fp, _) = owner(&b, &id, &h).await?;
    let name = input.name.trim();
    if name.is_empty() || name.len() > 64 || name.chars().any(char::is_control) {
        return Err(Code::BAD_REQUEST);
    }
    let slot = format!("private-{:032x}", rand::random::<u128>());
    let ticket = secret();
    let pool = db(&b)?;
    let mut tx = pool
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(unavailable)?;
    sqlx::query(
        "DELETE FROM ssh_private_workers WHERE public_key IS NULL AND expires<=unixepoch()",
    )
    .execute(&mut *tx)
    .await
    .map_err(unavailable)?;
    let taken: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM ssh_private_workers WHERE owner=? AND name=? COLLATE NOCASE)",
    )
    .bind(&fp)
    .bind(name)
    .fetch_one(&mut *tx)
    .await
    .map_err(unavailable)?;
    if taken {
        return Err(Code::CONFLICT);
    }
    let added=sqlx::query("INSERT INTO ssh_private_workers(slot,owner,name,ticket,expires)
        SELECT ?,?,?,?,unixepoch()+600 WHERE (SELECT count(*) FROM ssh_private_workers WHERE owner=?)<8")
        .bind(&slot).bind(&fp).bind(name).bind(hash(&ticket)).bind(&fp).execute(&mut *tx).await.map_err(unavailable)?;
    if added.rows_affected() != 1 {
        return Err(Code::TOO_MANY_REQUESTS);
    }
    tx.commit().await.map_err(unavailable)?;
    Ok((
        [("cache-control", "no-store")],
        Json(json!({"slot":slot,"ticket":ticket})),
    )
        .into_response())
}

async fn cancel(
    State(b): State<App>,
    Path((id, slot)): Path<(String, String)>,
    h: HeaderMap,
) -> Api<Code> {
    same_origin(&h)?;
    let (fp, _) = owner(&b, &id, &h).await?;
    let deleted = sqlx::query(
        "DELETE FROM ssh_private_workers WHERE slot=? AND owner=? AND public_key IS NULL",
    )
    .bind(slot)
    .bind(fp)
    .execute(db(&b)?)
    .await
    .map_err(unavailable)?;
    if deleted.rows_affected() == 0 {
        return Err(Code::NOT_FOUND);
    }
    Ok(Code::NO_CONTENT)
}

#[derive(Deserialize)]
struct Enrollment {
    #[serde(default)]
    storage_only:bool,
    ticket: String,
    public_key: String,
    identity: String,
    token: String,
}
async fn enroll(State(b): State<App>, Json(v): Json<Enrollment>) -> Api<Response> {
    let key = russh::keys::PublicKey::from_openssh(&v.public_key).map_err(|_| Code::BAD_REQUEST)?;
    if !key.key_data().is_ed25519()
        || v.identity.len() != 32
        || v.token.len() != 64
        || v.ticket.len() != 64
        || !v
            .identity
            .bytes()
            .chain(v.token.bytes())
            .chain(v.ticket.bytes())
            .all(|c| c.is_ascii_hexdigit())
    {
        return Err(Code::BAD_REQUEST);
    }
    let public_key = format!(
        "ssh-ed25519 {}",
        key.to_openssh()
            .map_err(|_| Code::BAD_REQUEST)?
            .split_whitespace()
            .nth(1)
            .ok_or(Code::BAD_REQUEST)?
    );
    let host_key =
        std::env::var("UNKERNEL_BYOC_HOST_KEY").map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    let mut tx = db(&b)?
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(unavailable)?;
    let slot:String=sqlx::query_scalar("SELECT slot FROM ssh_private_workers WHERE ticket=? AND expires>unixepoch() AND public_key IS NULL")
        .bind(hash(&v.ticket)).fetch_optional(&mut *tx).await.map_err(unavailable)?.ok_or(Code::UNAUTHORIZED)?;
    let port: i64 =
        sqlx::query_scalar("SELECT coalesce(max(port),31999)+1 FROM ssh_private_workers")
            .fetch_one(&mut *tx)
            .await
            .map_err(unavailable)?;
    if port > 44999 {
        return Err(Code::INSUFFICIENT_STORAGE);
    }
    sqlx::query("UPDATE ssh_private_workers SET ticket=NULL,public_key=?,identity=?,token=?,port=? WHERE slot=?")
        .bind(public_key).bind(v.identity).bind(v.token).bind(port).bind(&slot).execute(&mut *tx).await.map_err(unavailable)?;
    if v.storage_only { sqlx::query("INSERT INTO ssh_storage_only VALUES(?)").bind(&slot).execute(&mut *tx).await.map_err(unavailable)?; }
    tx.commit().await.map_err(unavailable)?;
    Ok((
        [("cache-control", "no-store")],
        Json(json!({"port":port,"host_key":host_key})),
    )
        .into_response())
}

#[derive(Deserialize)]
struct Placement {
    os: String,
}
async fn select(
    State(b): State<App>,
    Path((id, slot)): Path<(String, String)>,
    h: HeaderMap,
    Json(v): Json<Placement>,
) -> Api<Code> {
    same_origin(&h)?;
    let (fp, _) = owner(&b, &id, &h).await?;
    super::super::config::Guest::from_str(&v.os, false).map_err(|_| Code::BAD_REQUEST)?;
    let row:Option<(u16,String,String)>=sqlx::query_as("SELECT port,identity,token FROM ssh_private_workers WHERE slot NOT IN (SELECT slot FROM ssh_storage_only) AND slot=? AND owner=? AND public_key IS NOT NULL")
        .bind(&slot).bind(&fp).fetch_optional(db(&b)?).await.map_err(unavailable)?;
    let (port, identity, token) = row.ok_or(Code::NOT_FOUND)?;
    let mut profile = (*b).clone();
    profile.guest_scope = (Some(v.os.as_str()) != b.quota["guest"].as_str()).then(|| v.os.clone());
    profile.quota["guest"] = json!(v.os);
    let key = profile.owner_key(&fp);
    let node = super::super::relocation::Node {
        slot: slot.clone(),
        identity,
        api: format!("http://127.0.0.1:{port}"),
        token: Some(token),
    };
    if node
        .eligibility(&profile, profile.quota.clone(), false)
        .await
        != super::super::relocation::Availability::Ready
    {
        return Err(Code::SERVICE_UNAVAILABLE);
    }
    let mut tx = db(&b)?
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(unavailable)?;
    let current: Option<String> =
        sqlx::query_scalar("SELECT slot FROM ssh_placements WHERE fingerprint=?")
            .bind(&key)
            .fetch_optional(&mut *tx)
            .await
            .map_err(unavailable)?;
    if let Some(existing) = current {
        return if existing == slot {
            Ok(Code::NO_CONTENT)
        } else {
            Err(Code::CONFLICT)
        };
    }
    sqlx::query("INSERT OR IGNORE INTO ssh_guest_owners(owner,fingerprint,guest) VALUES(?,?,?)")
        .bind(&key)
        .bind(&fp)
        .bind(v.os)
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
    reserve(&mut tx, &b, &slot, &fp, &key)
        .await
        .map_err(|_| Code::FORBIDDEN)?;
    tx.commit().await.map_err(unavailable)?;
    Ok(Code::NO_CONTENT)
}

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/v1/workspaces/{id}/workers", get(workers).post(register))
        .route(
            "/v1/workspaces/{id}/workers/{slot}",
            axum::routing::delete(cancel),
        )
        .route(
            "/v1/workspaces/{id}/workers/{slot}/resources",
            get(resources),
        )
        .route("/v1/workspaces/{id}/workers/{slot}/placement", post(select))
        .route("/v1/workspaces/private-worker/enroll", post(enroll))
        .route(
            "/v1/workspaces/private-worker/agent.sh",
            get(|| async { include_str!("../../../../examples/private-worker/agent.sh") }),
        )
        .route(
            "/v1/workspaces/private-worker/agent.py",
            get(|| async { include_str!("../../../../examples/private-worker/agent.sh") }),
        )
}
