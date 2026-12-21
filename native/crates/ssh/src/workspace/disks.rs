// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use super::*;
use axum::extract::{FromRequest, Request};

#[path = "disk_control_wire.rs"]
mod wire;
#[path = "provider_control.rs"]
mod provider_control;
const PROTOBUF: &str = "application/protobuf";

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route(
            "/v1/workspaces/volume-access",
            axum::routing::post(access).layer(axum::extract::DefaultBodyLimit::max(512 * 1024)),
        )
        .route("/v1/workspaces/volume-access/stream", get(stream_disk))
        .route("/v1/workspaces/volume-access/provider", get(provider_stream))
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
        let endpoint = format!("{}#{}", worker.api, node);
        let payload = provider_control::encode(&endpoint, &body);
        let path = if payload.is_some() { "/v1/workspace-disks/control" } else { "/v1/workspace-disks" };
        let url = worker
            .api
            .join(path)
            .map_err(|_| Code::BAD_GATEWAY)?;
        let request = worker
            .http
            .post(url.as_str())
            .header("Authorization", format!("Bearer {}", worker.token))
            .header("X-Unkernel-Node", &node)
            .config()
            .timeout_global(Some(Duration::from_secs(10)))
            .build();
        let mut response = match &payload {
            Some(bytes) => request.header("Content-Type", PROTOBUF).send(bytes.as_slice()),
            None => request.send_json(&body),
        }
            .map_err(|_| Code::BAD_GATEWAY)?;
        let status = response.status();
        if !status.is_success() {
            if payload.is_some() && matches!(status.as_u16(), 404 | 405 | 415) {
                provider_control::remember(endpoint, false);
            }
            return Err(Code::from_u16(status.as_u16()).unwrap_or(Code::BAD_GATEWAY));
        }
        if payload.is_some() {
            if response.headers().get("content-type").and_then(|v| v.to_str().ok()) != Some(PROTOBUF) {
                return Err(Code::BAD_GATEWAY);
            }
            let bytes = response.body_mut().with_config().limit(4096).read_to_vec().map_err(|_| Code::BAD_GATEWAY)?;
            return provider_control::decode(&bytes, &body["op"]);
        }
        if response.headers().get(provider_control::ADVERTISE).and_then(|v| v.to_str().ok()) == Some(provider_control::VERSION) {
            provider_control::remember(endpoint, true);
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

pub(super) fn verified_formats(node: &Value, os: &str) -> Vec<String> {
    let config = std::env::var("UNKERNEL_VERIFIED_DISK_FORMATS").unwrap_or_default();
    let catalog: Value = serde_json::from_str(&config).unwrap_or(Value::Null);
    let choices: &[&str] = match os.strip_suffix("-vm").unwrap_or(os) {
        "freebsd" => &["zfs", "ufs"],
        "openbsd" | "netbsd" => &["ffs"],
        _ => &["btrfs", "zfs"],
    };
    choices.iter().copied().filter(|format| {
        catalog[node.as_str().unwrap_or("")][os].as_array()
            .is_some_and(|formats| formats.iter().any(|entry| entry.as_str() == Some(*format)))
    }).map(str::to_owned).collect()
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
                    let reply = call(worker.clone(), node.clone(), json!({"action":"list","owner":fp,"include_formats":true})).await?;
                    let (rows, formats) = if reply.is_array() {
                        (reply, json!([]))
                    } else { (reply["disks"].clone(), reply["formats"].clone()) };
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
                    Ok(json!({"node":node,"name":name,"disks":rows,"formats":formats,"available_bytes":space}))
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
    filesystem: Option<String>,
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
        filesystem,
    } = input;
    if !matches!(action.as_str(), "create" | "create-formatted" | "attach" | "detach" | "delete") {
        return Err(Code::BAD_REQUEST);
    }
    if disk.len() != 64 || !disk.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(Code::BAD_REQUEST);
    }
    let slot:String=sqlx::query_scalar("SELECT w.slot FROM ssh_disk_servers w WHERE w.identity=? AND (w.owner IS NULL OR w.owner=?)")
        .bind(&node).bind(&fp).fetch_optional(db(&b)?).await.map_err(|_|Code::SERVICE_UNAVAILABLE)?.ok_or(Code::NOT_FOUND)?;
    let provider = server(&b, &fp, &slot).await?;
    let filesystem = filesystem.as_deref().unwrap_or("raw");
    if action == "create-formatted" {
        let (_, os) = accounts(&b, &fp).await?.into_iter().find(|(k, _)| *k == key).ok_or(Code::NOT_FOUND)?;
        let (_, guest) = machine(&b, &fp, &key).await?;
        if guest["id"] != instance || !verified_formats(&guest["disk_node"], &os).iter().any(|f| f == filesystem) {
            return Err(Code::CONFLICT);
        }
    } else if filesystem != "raw" {
        return Err(Code::BAD_REQUEST);
    }
    if matches!(action.as_str(), "create" | "create-formatted" | "delete") {
        let disk = if action != "delete" {
            sqlx::query("INSERT OR IGNORE INTO ssh_volume_nodes VALUES(?,?,?)")
                .bind(&fp)
                .bind(&slot)
                .bind(&node)
                .execute(db(&b)?)
                .await
                .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
            if action == "create-formatted" {
                hex::encode(hash(&format!("formatted-volume:{fp}:{node}:{disk}")))
            } else {
                hex::encode(hash(&format!("volume:{fp}:{disk}")))
            }
        } else {
            disk
        };
        call(
            provider,
            node,
            json!({"action":action,"owner":fp,"disk":disk,"name":name,"gib":gib,"filesystem":filesystem}),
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
            {
                let format = disk_row["filesystem"].as_str().filter(|f| *f != "raw").ok_or(Code::CONFLICT)?;
                let (_, os) = accounts(&b, &fp).await?.into_iter().find(|(k, _)| *k == key).ok_or(Code::NOT_FOUND)?;
                body["filesystem"] = json!(format);
                if !verified_formats(&guest["disk_node"], &os).iter().any(|f| f == format) {
                    return Err(Code::CONFLICT);
                }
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
        call(worker.clone(), compute, body).await?;
        if action == "attach" {
            worker_action(worker.clone(), &instance, "start").await?;
            b.state.set_sandbox_stopped(&key, false).await.map_err(|_| Code::SERVICE_UNAVAILABLE)?;
            let deadline = tokio::time::Instant::now() + Duration::from_secs(180);
            loop {
                let status = usage(worker.clone(), key.clone()).await?;
                if status["id"] != instance { return Err(Code::CONFLICT); }
                if status["state"] == "running" && status["mounted_disks"].as_array()
                    .is_some_and(|ids| ids.iter().any(|id| id.as_str() == Some(disk.as_str()))) { break; }
                if status["state"] == "exited" { return Err(Code::BAD_GATEWAY); }
                if tokio::time::Instant::now() >= deadline { return Err(Code::GATEWAY_TIMEOUT); }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    }
    Ok(Code::NO_CONTENT)
}

fn decode_control(bytes: &[u8]) -> Api<Value> {
    use prost::Message;
    use wire::control_request::Operation;
    let request = wire::ControlRequest::decode(bytes).map_err(|_| Code::BAD_REQUEST)?;
    let operation = Operation::try_from(request.operation).map_err(|_| Code::BAD_REQUEST)?;
    if operation == Operation::Unspecified {
        return Err(Code::BAD_REQUEST);
    }
    Ok(json!({"op": operation.as_str_name().to_ascii_lowercase(), "lease": request.lease, "stream": request.stream}))
}

fn control_response(binary: bool, result: Value) -> Api<Response> {
    if !binary {
        return Ok(([("cache-control", "no-store")], Json(result)).into_response());
    }
    use prost::Message;
    // Empty replies acknowledge mutations. Only OPEN returns a descriptor.
    let opened = if result.is_null() {
        None
    } else {
        let direct = result.get("direct").filter(|v| !v.is_null()).map(|v| {
            Ok::<_, Code>(wire::DirectEndpoint {
                host: v["host"].as_str().ok_or(Code::BAD_GATEWAY)?.into(),
                port: u16::try_from(v["port"].as_u64().ok_or(Code::BAD_GATEWAY)?)
                    .map_err(|_| Code::BAD_GATEWAY)?.into(),
                ticket: v["ticket"].as_str().ok_or(Code::BAD_GATEWAY)?.into(),
            })
        }).transpose()?;
        Some(wire::OpenedVolume {
            lease: result["lease"].as_str().ok_or(Code::BAD_GATEWAY)?.into(),
            size: result["size"].as_u64().ok_or(Code::BAD_GATEWAY)?,
            stream: if result["stream"] == 1 { 1 } else { 0 },
            direct,
        })
    };
    let bytes = wire::ControlResponse { opened }.encode_to_vec();
    Ok(([("content-type", PROTOBUF), ("cache-control", "no-store")], bytes).into_response())
}

// Provider and volume identities are resolved from the capability on every call.
async fn access(State(b): State<App>, request: Request) -> Api<Response> {
    let h = request.headers();
    let token = bearer(h)?.to_owned();
    let binary = h.get("content-type").and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(';').next().unwrap_or("").trim().eq_ignore_ascii_case(PROTOBUF));
    let prefers_binary = h.get("accept").and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case(PROTOBUF));
    let input = if binary {
        let bytes = axum::body::to_bytes(request.into_body(), 4096).await.map_err(|_| Code::PAYLOAD_TOO_LARGE)?;
        decode_control(&bytes)?
    } else {
        match Json::<Value>::from_request(request, &b).await {
            Ok(Json(value)) => value,
            Err(rejection) => return Ok(rejection.into_response()),
        }
    };
    let (fp,node,disk,instance,slot,revoked)=link(&b,&token).await?;
    let op = input["op"].as_str().ok_or(Code::BAD_REQUEST)?;
    if !matches!(
        op,
        "attach" | "detach" | "open" | "release" | "read" | "write" | "flush" | "renew"
    ) {
        return Err(Code::BAD_REQUEST);
    }
    let binary = binary || (prefers_binary && matches!(op, "attach" | "detach" | "open" | "release" | "renew"));
    if revoked.is_some() {
        return if op == "detach" {
            control_response(binary, Value::Null)
        } else {
            Err(Code::UNAUTHORIZED)
        };
    }
    let worker=server(&b,&fp,&slot).await?;
    // Use only the registered address of a shared worker. BYOC endpoints may
    // be behind a loopback SSH tunnel and must never supply dial destinations.
    let direct = if op=="open" && input["stream"]==1 {
        let shared: bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM ssh_disk_servers WHERE slot=? AND identity=? AND owner IS NULL)")
            .bind(&slot).bind(&node).fetch_one(db(&b)?).await.map_err(|_|Code::SERVICE_UNAVAILABLE)?;
        worker.api.host_str().filter(|_|shared).and_then(|host|host.parse::<std::net::Ipv4Addr>().ok())
            .filter(|ip|ip.octets()[0]==100 && (64..128).contains(&ip.octets()[1])).map(|ip|ip.to_string())
    } else {None};
    let mut result=call(worker,node,json!({"action":"peer","owner":fp,"disk":disk,"instance":instance,
        "op":op,"lease":input["lease"],"offset":input["offset"],"length":input["length"],"data":input["data"],
        "bind":direct,"stream":input["stream"]})).await?;
    if op=="open" && result.is_object() {
        if direct.is_some() && result["direct"].is_object() { result["direct"]["host"]=json!(direct); }
        else {result["direct"]=Value::Null;}
    }
    if op == "detach" {
        sqlx::query("UPDATE ssh_volume_links SET revoked=unixepoch() WHERE token=?")
            .bind(hash(&token))
            .execute(db(&b)?)
            .await
            .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    }
    control_response(binary, result)
}

fn bearer(h: &HeaderMap) -> Api<&str> {
    h.get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .filter(|v| v.len() == 64 && v.bytes().all(|c| c.is_ascii_hexdigit()))
        .ok_or(Code::UNAUTHORIZED)
}

type Link = (String, String, String, String, String, Option<i64>);

async fn link(b: &App, token: &str) -> Api<Link> {
    sqlx::query_as(
        "SELECT l.owner,l.node,l.disk,l.instance,w.slot,l.revoked FROM ssh_volume_links l JOIN ssh_disk_servers w ON w.identity=l.node AND w.slot=l.slot WHERE l.token=? AND (w.owner IS NULL OR w.owner=l.owner)")
        .bind(hash(token)).fetch_optional(db(b)?).await.map_err(|_|Code::SERVICE_UNAVAILABLE)?.ok_or(Code::UNAUTHORIZED)
}

// UKDISK allows a 1 MiB payload and a 13-byte request header.
const DISK_FRAME: usize = 1024 * 1024 + 13;

type Socket = axum::extract::ws::WebSocket;
type Pending = std::collections::HashMap<String, tokio::sync::oneshot::Sender<Socket>>;
fn pending() -> &'static std::sync::Mutex<Pending> {
    static PENDING: std::sync::OnceLock<std::sync::Mutex<Pending>> = std::sync::OnceLock::new();
    PENDING.get_or_init(Default::default)
}

struct PairTicket(String);
impl Drop for PairTicket {
    fn drop(&mut self) {
        pending().lock().unwrap().remove(&self.0);
    }
}

async fn provider_stream(h: HeaderMap, ws: WebSocketUpgrade) -> Api<Response> {
    let sender = pending()
        .lock()
        .unwrap()
        .remove(bearer(&h)?)
        .ok_or(Code::UNAUTHORIZED)?;
    Ok(ws
        .max_frame_size(DISK_FRAME)
        .max_message_size(DISK_FRAME)
        .on_upgrade(move |socket| async move {
            let _ = sender.send(socket);
        }))
}

async fn stream_disk(State(b): State<App>, h: HeaderMap, ws: WebSocketUpgrade) -> Api<Response> {
    let token = bearer(&h)?.to_owned();
    let (fp, node, disk, instance, slot, revoked) = link(&b, &token).await?;
    if revoked.is_some() {
        return Err(Code::UNAUTHORIZED);
    }
    let lease = h
        .get("x-volume-lease")
        .and_then(|v| v.to_str().ok())
        .filter(|v| v.len() == 64 && v.bytes().all(|c| c.is_ascii_hexdigit()))
        .ok_or(Code::UNAUTHORIZED)?;
    let worker = server(&b, &fp, &slot).await?;
    let origin = std::env::var("UNKERNEL_VOLUME_RELAY_ORIGIN")
        .ok()
        .or_else(origin)
        .ok_or(Code::SERVICE_UNAVAILABLE)?;
    let mut callback = url::Url::parse(&origin).map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    if callback.scheme() != "https"
        || callback.origin().ascii_serialization() != origin.trim_end_matches('/')
    {
        return Err(Code::SERVICE_UNAVAILABLE);
    }
    callback
        .set_scheme("wss")
        .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    callback.set_path("/v1/workspaces/volume-access/provider");
    let ticket = PairTicket(secret());
    let (send, recv) = tokio::sync::oneshot::channel();
    {
        let mut tickets = pending().lock().unwrap();
        if tickets.len() >= 256 {
            return Err(Code::TOO_MANY_REQUESTS);
        }
        tickets.insert(ticket.0.clone(), send);
    }
    call(
        worker,
        node,
        json!({"action":"peer","op":"relay","owner":fp,"disk":disk,"instance":instance,
        "lease":lease,"url":callback.as_str(),"ticket":ticket.0}),
    )
    .await?;
    let mut provider = tokio::time::timeout(Duration::from_secs(8), recv)
        .await
        .map_err(|_| Code::GATEWAY_TIMEOUT)?
        .map_err(|_| Code::BAD_GATEWAY)?;
    Ok(ws
        .max_frame_size(DISK_FRAME)
        .max_message_size(DISK_FRAME)
        .on_upgrade(move |mut consumer| async move {
            let mut check = tokio::time::interval(Duration::from_secs(15));
            loop {
                let (message, target) = tokio::select! {
                    v=consumer.next()=>(v,&mut provider),
                    v=provider.next()=>(v,&mut consumer),
                    _=check.tick()=>{
                        if !matches!(link(&b,&token).await,Ok((_,_,_,_,_,None))){break;}
                        continue;
                    }
                };
                match message {
                    Some(Ok(Message::Binary(bytes))) => {
                        if !matches!(
                            tokio::time::timeout(
                                Duration::from_secs(30),
                                target.send(Message::Binary(bytes))
                            )
                            .await,
                            Ok(Ok(()))
                        ) {
                            break;
                        }
                    }
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                    _ => break,
                }
            }
        }))
}
