// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use super::*;

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/v1/workspaces/{id}/shares", get(list).delete(revoke))
        .route(
            "/v1/workspaces/{id}/guests/{key}/instances/{instance}/share",
            post(publish),
        )
        .route("/v1/workspaces/{id}/shares/fork", post(fork))
}

fn unavailable(_: sqlx::Error) -> Code {
    Code::SERVICE_UNAVAILABLE
}

fn valid_token(token: &str) -> bool {
    token.len() == 64
        && token
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

pub(super) async fn worker(b: &App, slot: &str) -> Api<App> {
    let (api, identity, token): (String, String, Option<String>) =
        sqlx::query_as("SELECT api,identity,token FROM ssh_workers WHERE slot=?")
            .bind(slot)
            .fetch_optional(db(b)?)
            .await
            .map_err(unavailable)?
            .ok_or(Code::SERVICE_UNAVAILABLE)?;
    let mut route = (**b).clone();
    route.api = api.parse().map_err(|_| Code::BAD_GATEWAY)?;
    route.node_id = Some(identity);
    if let Some(token) = token {
        route.token = token;
    }
    Ok(Arc::new(route))
}

async fn call_worker(worker: App, path: String, body: Option<Value>) -> Api<Code> {
    tokio::task::spawn_blocking(move || {
        let url = worker.api.join(&path).map_err(|_| Code::BAD_GATEWAY)?;
        let auth = format!("Bearer {}", worker.token);
        let node = worker.node_id.as_deref().ok_or(Code::BAD_GATEWAY)?;
        let status = if let Some(body) = body {
            worker
                .http
                .post(url.as_str())
                .header("Authorization", &auth)
                .header("X-Unkernel-Node", node)
                .config()
                .timeout_global(Some(Duration::from_secs(200)))
                .build()
                .send_json(body)
                .map_err(|_| Code::BAD_GATEWAY)?
                .status()
        } else {
            worker
                .http
                .delete(url.as_str())
                .header("Authorization", &auth)
                .header("X-Unkernel-Node", node)
                .call()
                .map_err(|_| Code::BAD_GATEWAY)?
                .status()
        };
        Ok(Code::from_u16(status.as_u16()).unwrap_or(Code::BAD_GATEWAY))
    })
    .await
    .map_err(|_| Code::BAD_GATEWAY)?
}

fn url_for(token: &str) -> Api<String> {
    let origin = origin().ok_or(Code::SERVICE_UNAVAILABLE)?;
    Ok(format!("{origin}/share#fork={token}"))
}

async fn list(State(b): State<App>, Path(id): Path<String>, h: HeaderMap) -> Api<Response> {
    let (fp, _) = owner(&b, &id, &h).await?;
    let rows: Vec<(String, String, String, bool)> = sqlx::query_as(
        "SELECT token,instance,guest,ready FROM ssh_disk_shares WHERE publisher=? ORDER BY rowid DESC",
    ).bind(fp).fetch_all(db(&b)?).await.map_err(unavailable)?;
    let shares = rows.into_iter().map(|(token, instance, guest, ready)| {
        Ok(json!({"url":url_for(&token)?, "token":token, "instance":instance, "guest":guest, "ready":ready}))
    }).collect::<Api<Vec<_>>>()?;
    Ok(([("cache-control", "no-store")], Json(shares)).into_response())
}

async fn publish(
    State(b): State<App>,
    Path((id, key, instance)): Path<(String, String, String)>,
    h: HeaderMap,
) -> Api<Code> {
    same_origin(&h)?;
    let (fp, _) = owner(&b, &id, &h).await?;
    if !valid_token(&key) || !valid_token(&instance) {
        return Err(Code::NOT_FOUND);
    }
    let (_, info) = machine(&b, &fp, &key).await?;
    if info["id"] != instance || info["state"] != "exited" || info["can_share"] != true {
        return Err(Code::CONFLICT);
    }
    let (slot, guest): (String, String) = sqlx::query_as("SELECT p.slot,coalesce(g.guest,?) FROM ssh_placements p LEFT JOIN ssh_guest_owners g ON g.owner=p.fingerprint WHERE p.fingerprint=? AND coalesce(g.fingerprint,p.fingerprint)=?")
        .bind(b.quota["guest"].as_str().unwrap_or("alpine")).bind(&key).bind(&fp).fetch_optional(db(&b)?).await.map_err(unavailable)?.ok_or(Code::NOT_FOUND)?;
    if slot.starts_with("private-") {
        return Err(Code::FORBIDDEN);
    }
    let route = worker(&b, &slot).await?;
    let token: String = sqlx::query_scalar(
        "INSERT INTO ssh_disk_shares(token,publisher,source,instance,slot,guest) VALUES(?,?,?,?,?,?)
         ON CONFLICT(instance) DO UPDATE SET instance=excluded.instance RETURNING token",
    ).bind(secret()).bind(&fp).bind(&key).bind(&instance).bind(&slot).bind(&guest)
        .fetch_one(db(&b)?).await.map_err(unavailable)?;
    let checkpoint = hex::encode(hash(&token));
    tokio::spawn(async move {
        let _guard = b
            .state
            .checkpoint_lock(&checkpoint)
            .await
            .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
        let _source_guard = b
            .state
            .sandbox_lock(&key)
            .await
            .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
        let saved: (String, bool) =
            sqlx::query_as("SELECT slot,ready FROM ssh_disk_shares WHERE token=? AND publisher=?")
                .bind(&token)
                .bind(&fp)
                .fetch_optional(db(&b)?)
                .await
                .map_err(unavailable)?
                .ok_or(Code::NOT_FOUND)?;
        if saved.1 {
            return Ok(Code::CREATED);
        }
        if saved.0 != slot {
            return Err(Code::CONFLICT);
        }
        let status = call_worker(
            route,
            format!("/v1/disk-checkpoints/{checkpoint}/capture"),
            Some(json!({"owner":key,"instance":instance})),
        )
        .await?;
        if status != Code::CREATED {
            return Err(status);
        }
        sqlx::query("UPDATE ssh_disk_shares SET ready=1 WHERE token=?")
            .bind(&token)
            .execute(db(&b)?)
            .await
            .map_err(unavailable)?;
        Ok(status)
    })
    .await
    .map_err(|_| Code::SERVICE_UNAVAILABLE)?
}

async fn revoke(
    State(b): State<App>,
    Path(id): Path<String>,
    h: HeaderMap,
    Json(body): Json<ShareInput>,
) -> Api<Code> {
    same_origin(&h)?;
    let (fp, _) = owner(&b, &id, &h).await?;
    let token = body.token;
    if !valid_token(&token) {
        return Err(Code::NOT_FOUND);
    }
    let checkpoint = hex::encode(hash(&token));
    tokio::spawn(async move {
        let _guard = b
            .state
            .checkpoint_lock(&checkpoint)
            .await
            .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
        let slot: String = sqlx::query_scalar(
            "UPDATE ssh_disk_shares SET ready=0 WHERE token=? AND publisher=? RETURNING slot",
        )
        .bind(&token)
        .bind(&fp)
        .fetch_optional(db(&b)?)
        .await
        .map_err(unavailable)?
        .ok_or(Code::NOT_FOUND)?;
        let route = worker(&b, &slot).await?;
        let status = call_worker(route, format!("/v1/disk-checkpoints/{checkpoint}"), None).await?;
        if status != Code::NO_CONTENT {
            return Err(status);
        }
        sqlx::query("DELETE FROM ssh_disk_shares WHERE token=?")
            .bind(&token)
            .execute(db(&b)?)
            .await
            .map_err(unavailable)?;
        Ok(status)
    })
    .await
    .map_err(|_| Code::SERVICE_UNAVAILABLE)?
}

#[derive(Deserialize)]
struct ShareInput {
    token: String,
}

async fn fork(
    State(b): State<App>,
    Path(id): Path<String>,
    h: HeaderMap,
    Json(body): Json<ShareInput>,
) -> Api<Code> {
    same_origin(&h)?;
    let (fp, _) = owner(&b, &id, &h).await?;
    let token = body.token;
    if !valid_token(&token) {
        return Err(Code::NOT_FOUND);
    }
    let checkpoint = hex::encode(hash(&token));
    tokio::spawn(async move {
        let _guard = b.state.checkpoint_lock(&checkpoint).await.map_err(|_| Code::SERVICE_UNAVAILABLE)?;
        let (slot, guest): (String, String) = sqlx::query_as(
            "SELECT slot,guest FROM ssh_disk_shares WHERE token=? AND ready=1",
        ).bind(&token).fetch_optional(db(&b)?).await.map_err(unavailable)?.ok_or(Code::NOT_FOUND)?;
        let child = hex::encode(hash(&format!("unkernel-disk-fork:v1:{fp}:{token}")));
        let _child_guard = b.state.sandbox_lock(&child).await.map_err(|_| Code::SERVICE_UNAVAILABLE)?;
        let mut profile = (*b).clone();
        profile.quota["guest"] = json!(guest);
        let route = worker(&b, &slot).await?;
        if profile.pinned_workers().is_some_and(|pins| !route.node_id.as_ref().is_some_and(|id| pins.contains(id))) {
            return Err(Code::CONFLICT);
        }
        if !profile.reserve_first_machine(&child, std::slice::from_ref(&slot)).await.map_err(|_| Code::TOO_MANY_REQUESTS)? {
            return Err(Code::CONFLICT);
        }
        let login = format!("branch-{}", b.state.rex_name(&child).await.map_err(|_| Code::SERVICE_UNAVAILABLE)?);
        let database = db(&b)?;
        let mut tx = database.begin().await.map_err(unavailable)?;
        let assigned: String = sqlx::query_scalar("SELECT slot FROM ssh_placements WHERE fingerprint=?")
            .bind(&child).fetch_one(&mut *tx).await.map_err(unavailable)?;
        if assigned != slot { return Err(Code::CONFLICT); }
        sqlx::query("INSERT OR IGNORE INTO ssh_guest_owners(owner,fingerprint,guest) VALUES(?,?,?)")
            .bind(&child).bind(&fp).bind(&guest).execute(&mut *tx).await.map_err(unavailable)?;
        sqlx::query("INSERT OR IGNORE INTO ssh_branch_logins(owner,login) VALUES(?,?)")
            .bind(&child).bind(login).execute(&mut *tx).await.map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)?;
        let status = call_worker(route, format!("/v1/disk-checkpoints/{checkpoint}/fork"), Some(json!({
            "owner":child,"seconds":profile.quota["daily_seconds"],"network":profile.quota["network"]
        }))).await?;
        if status == Code::CREATED { return Ok(status); }
        if matches!(status, Code::NOT_FOUND | Code::TOO_MANY_REQUESTS | Code::UNPROCESSABLE_ENTITY) {
            let mut tx = database.begin().await.map_err(unavailable)?;
            for sql in ["DELETE FROM ssh_branch_logins WHERE owner=?", "DELETE FROM ssh_guest_owners WHERE owner=?", "DELETE FROM ssh_placements WHERE fingerprint=?"] {
                sqlx::query(sql).bind(&child).execute(&mut *tx).await.map_err(unavailable)?;
            }
            tx.commit().await.map_err(unavailable)?;
        }
        Err(status)
    }).await.map_err(|_| Code::SERVICE_UNAVAILABLE)?
}
