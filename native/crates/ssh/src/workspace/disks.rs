// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use super::*;

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route(
            "/v1/workspaces/volume-access",
            axum::routing::post(access).layer(axum::extract::DefaultBodyLimit::max(512 * 1024)),
        )
        .route("/v1/workspaces/{id}/disks", get(list).post(change))
}

async fn server(b: &App, fp: &str, slot: &str) -> Api<App> {
    let (api,node,token):(String,String,Option<String>)=sqlx::query_as("SELECT api,identity,token FROM ssh_disk_servers WHERE slot=? AND (owner IS NULL OR owner=?)")
        .bind(slot).bind(fp).fetch_optional(db(b)?).await.map_err(|_|Code::SERVICE_UNAVAILABLE)?.ok_or(Code::NOT_FOUND)?;
    let mut worker = (**b).clone();
    worker.api = api.parse().map_err(|_| Code::BAD_GATEWAY)?;
    worker.node_id = Some(node);
    if let Some(token) = token {
        worker.token = token;
    }
    Ok(Arc::new(worker))
}

async fn call(worker: App, node: String, body: Value) -> Api<Value> {
    if worker.node_id.as_ref() != Some(&node) {
        return Err(Code::CONFLICT);
    }
    tokio::task::spawn_blocking(move || {
        let url = worker
            .api
            .join("/v1/workspace-disks")
            .map_err(|_| Code::BAD_GATEWAY)?;
        let mut response = worker
            .http
            .post(url.as_str())
            .header("Authorization", format!("Bearer {}", worker.token))
            .header("X-Unkernel-Node", &node)
            .config()
            .timeout_global(Some(Duration::from_secs(10)))
            .build()
            .send_json(body)
            .map_err(|_| Code::BAD_GATEWAY)?;
        let status = response.status();
        if !status.is_success() {
            return Err(Code::from_u16(status.as_u16()).unwrap_or(Code::BAD_GATEWAY));
        }
        if status.as_u16() == 204 {
            return Ok(Value::Null);
        }
        response
            .body_mut()
            .read_json()
            .map_err(|_| Code::BAD_GATEWAY)
    })
    .await
    .map_err(|_| Code::SERVICE_UNAVAILABLE)?
}

async fn list(State(b): State<App>, Path(id): Path<String>, h: HeaderMap) -> Api<Response> {
    let (fp, _) = owner(&b, &id, &h).await?;
    let nodes: Vec<(String,String,String,bool)> = sqlx::query_as(
        "SELECT w.slot,w.identity,w.name,EXISTS(SELECT 1 FROM ssh_volume_nodes v WHERE v.owner=? AND v.node=w.identity)
         FROM ssh_disk_servers w WHERE w.owner IS NULL OR w.owner=? ORDER BY w.slot")
        .bind(&fp).bind(&fp).fetch_all(db(&b)?).await.map_err(|_|Code::SERVICE_UNAVAILABLE)?;
    let groups: Vec<_> = stream::iter(nodes)
        .map(|(slot, node, name, known)| {
            let b = b.clone();
            let fp = fp.clone();
            async move {
                let result = async {
                    let worker = server(&b, &fp, &slot).await?;
                    let rows = call(worker.clone(), node.clone(), json!({"action":"list","owner":fp})).await?;
                    if !rows.is_array() {
                        return Err(Code::BAD_GATEWAY);
                    }
                    let space = tokio::task::spawn_blocking(move || {
                        let url = worker.api.join("/v1/ssh-node/resources").ok()?;
                        let report: Value = worker.http.get(url.as_str())
                            .header("Authorization", format!("Bearer {}", worker.token))
                            .header("X-Unkernel-Node", worker.node_id.as_deref()?)
                            .config().timeout_global(Some(Duration::from_secs(3))).build()
                            .call().ok()?.body_mut().with_config().limit(4096).read_json().ok()?;
                        report["disk_bytes"].as_u64()
                    }).await.unwrap_or(None);
                    Ok(json!({"node":node,"name":name,"disks":rows,"available_bytes":space}))
                }.await;
                match result {
                    Ok(group) => Some(group),
                    _ if known => Some(json!({"node":node,"name":name,"disks":null})),
                    _ => None,
                }
            }
        })
        .buffer_unordered(8)
        .collect()
        .await;
    let mut groups: Vec<_> = groups.into_iter().flatten().collect();
    groups.sort_by(|a, b| {
        (a["name"].as_str(), a["node"].as_str()).cmp(&(b["name"].as_str(), b["node"].as_str()))
    });
    Ok(([("cache-control", "no-store")], Json(groups)).into_response())
}

#[derive(Deserialize)]
struct Input {
    action: String,
    #[serde(default)]
    key: String,
    #[serde(default)]
    instance: String,
    #[serde(default)]
    disk: String,
    node: String,
    name: Option<String>,
    gib: Option<u32>,
}
async fn change(
    State(b): State<App>,
    Path(id): Path<String>,
    h: HeaderMap,
    Json(input): Json<Input>,
) -> Api<Code> {
    same_origin(&h)?;
    let (fp, _) = owner(&b, &id, &h).await?;
    let Input {
        action,
        key,
        instance,
        disk,
        node,
        name,
        gib,
    } = input;
    if !matches!(action.as_str(), "create" | "attach" | "detach" | "delete") {
        return Err(Code::BAD_REQUEST);
    }
    if disk.len() != 64 || !disk.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(Code::BAD_REQUEST);
    }
    let slot:String=sqlx::query_scalar("SELECT w.slot FROM ssh_disk_servers w WHERE w.identity=? AND (w.owner IS NULL OR w.owner=?)")
        .bind(&node).bind(&fp).fetch_optional(db(&b)?).await.map_err(|_|Code::SERVICE_UNAVAILABLE)?.ok_or(Code::NOT_FOUND)?;
    let provider = server(&b, &fp, &slot).await?;
    if action == "create" || action == "delete" {
        let disk = if action == "create" {
            sqlx::query("INSERT OR IGNORE INTO ssh_volume_nodes VALUES(?,?,?)")
                .bind(&fp)
                .bind(&slot)
                .bind(&node)
                .execute(db(&b)?)
                .await
                .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
            hex::encode(hash(&format!("volume:{fp}:{disk}")))
        } else {
            disk
        };
        call(
            provider,
            node,
            json!({"action":action,"owner":fp,"disk":disk,"name":name,"gib":gib}),
        )
        .await?;
    } else {
        let _guard = b.state.sandbox_lock(&key).await.map_err(|_| Code::SERVICE_UNAVAILABLE)?;
        let (worker, guest) = machine(&b, &fp, &key).await?;
        let compute = worker.node_id.clone().ok_or(Code::CONFLICT)?;
        if guest["id"] != instance || guest["disk_node"] != compute {
            return Err(Code::CONFLICT);
        }
        let mut body =
            json!({"action":action,"owner":fp,"key":key,"instance":instance,"disk":disk});
        if action == "attach" {
            let disks = call(provider, node.clone(), json!({"action":"list","owner":fp})).await?;
            let disk_row = disks.as_array().and_then(|rows| rows.iter().find(|row| row["id"] == disk))
                .ok_or(Code::NOT_FOUND)?;
            if !disk_row["instance"].is_null() && disk_row["instance"] != instance {
                return Err(Code::CONFLICT);
            }
            match guest["state"].as_str() {
                Some("running" | "paused") => worker_action(worker.clone(), &instance, "stop").await?,
                Some("stopping" | "exited" | "stopped" | "created") => (),
                _ => return Err(Code::CONFLICT),
            }
            b.state.set_sandbox_stopped(&key, true).await.map_err(|_| Code::SERVICE_UNAVAILABLE)?;
            let mut state = guest;
            let deadline = tokio::time::Instant::now() + Duration::from_secs(180);
            while !matches!(state["state"].as_str(), Some("exited" | "stopped" | "created")) {
                if tokio::time::Instant::now() >= deadline { return Err(Code::GATEWAY_TIMEOUT); }
                tokio::time::sleep(Duration::from_secs(1)).await;
                state = usage(worker.clone(), key.clone()).await?;
                if state["id"] != instance { return Err(Code::CONFLICT); }
            }
        }
        if node != compute {
            let seed = secret();
            let mut tx = db(&b)?
                .begin()
                .await
                .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
            sqlx::query("DELETE FROM ssh_volume_links WHERE revoked<unixepoch()-86400")
                .execute(&mut *tx)
                .await
                .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
            if action == "attach" {
                sqlx::query("INSERT OR IGNORE INTO ssh_volume_links(token,seed,owner,node,disk,instance,slot) VALUES(?,?,?,?,?,?,?)")
                    .bind(hash(&seed)).bind(&seed).bind(&fp).bind(&node).bind(&disk).bind(&instance).bind(&slot)
                    .execute(&mut *tx).await.map_err(|_|Code::SERVICE_UNAVAILABLE)?;
            }
            let seed:Option<String>=sqlx::query_scalar("SELECT seed FROM ssh_volume_links WHERE owner=? AND node=? AND disk=? AND instance=? AND revoked IS NULL")
                .bind(&fp).bind(&node).bind(&disk).bind(&instance).fetch_optional(&mut *tx).await.map_err(|_|Code::SERVICE_UNAVAILABLE)?;
            tx.commit().await.map_err(|_| Code::SERVICE_UNAVAILABLE)?;
            let token = seed.unwrap_or_default();
            body["remote"] = json!({"url":format!("{}/v1/workspaces/volume-access",origin().ok_or(Code::SERVICE_UNAVAILABLE)?),"token":token,"node":node});
        }
        call(worker, compute, body).await?;
    }
    Ok(Code::NO_CONTENT)
}

// Provider and volume identities are resolved from the capability on every call.
async fn access(State(b): State<App>, h: HeaderMap, Json(input): Json<Value>) -> Api<Response> {
    let token = h
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .filter(|v| v.len() == 64)
        .ok_or(Code::UNAUTHORIZED)?;
    let (fp,node,disk,instance,slot,revoked):(String,String,String,String,String,Option<i64>)=sqlx::query_as(
        "SELECT l.owner,l.node,l.disk,l.instance,w.slot,l.revoked FROM ssh_volume_links l JOIN ssh_disk_servers w ON w.identity=l.node AND w.slot=l.slot WHERE l.token=? AND (w.owner IS NULL OR w.owner=l.owner)")
        .bind(hash(token)).fetch_optional(db(&b)?).await.map_err(|_|Code::SERVICE_UNAVAILABLE)?.ok_or(Code::UNAUTHORIZED)?;
    let op = input["op"].as_str().ok_or(Code::BAD_REQUEST)?;
    if !matches!(
        op,
        "attach" | "detach" | "open" | "release" | "read" | "write" | "flush"
    ) {
        return Err(Code::BAD_REQUEST);
    }
    if revoked.is_some() {
        return if op == "detach" {
            Ok(Json(Value::Null).into_response())
        } else {
            Err(Code::UNAUTHORIZED)
        };
    }
    let result=call(server(&b,&fp,&slot).await?,node,json!({"action":"peer","owner":fp,"disk":disk,"instance":instance,
        "op":op,"lease":input["lease"],"offset":input["offset"],"length":input["length"],"data":input["data"]})).await?;
    if op == "detach" {
        sqlx::query("UPDATE ssh_volume_links SET revoked=unixepoch() WHERE token=?")
            .bind(hash(token))
            .execute(db(&b)?)
            .await
            .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    }
    Ok(([("cache-control", "no-store")], Json(result)).into_response())
}
