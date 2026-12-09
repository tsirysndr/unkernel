// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use super::*;
use axum::{Extension, extract::DefaultBodyLimit, routing::delete};

const LIMIT: usize = 1024 * 1024;

pub(super) fn routes(profiles: crate::Profiles) -> Router<App> {
    Router::new()
        .route("/v1/workspaces/{id}/api-keys", get(keys).post(create_key))
        .route("/v1/workspaces/{id}/api-keys/{key}", delete(revoke_key))
        .route("/v1/workspaces/sdk/sandboxes", get(sandboxes).post(create))
        .route("/v1/workspaces/sdk/sandboxes/by-name/{name}", get(by_name))
        .route("/v1/workspaces/sdk/sandboxes/{key}", get(sandbox))
        .route(
            "/v1/workspaces/sdk/sandboxes/{key}/instances/{instance}",
            delete(remove),
        )
        .route("/v1/workspaces/sdk/sandboxes/{key}/pty", get(pty))
        .route("/v1/workspaces/sdk/sandboxes/{key}/exec", post(exec))
        .route(
            "/v1/workspaces/sdk/sandboxes/{key}/files",
            get(read_file).put(write_file),
        )
        .route("/v1/workspaces/sdk/sandboxes/{key}/{op}", post(lifecycle))
        .layer(DefaultBodyLimit::max(2 * LIMIT))
        .layer(Extension(profiles))
}

fn response(value: Value) -> Response {
    ([("cache-control", "no-store")], Json(value)).into_response()
}

#[derive(Deserialize)]
struct Label {
    name: String,
}

async fn keys(State(b): State<App>, Path(id): Path<String>, h: HeaderMap) -> Api<Response> {
    let (fp, _) = owner(&b, &id, &h).await?;
    let keys: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT id,name,created_at FROM ssh_sdk_keys WHERE fingerprint=? ORDER BY created_at DESC,id",
    )
    .bind(fp).fetch_all(db(&b)?).await.map_err(sql_error)?;
    Ok(response(json!(
        keys.into_iter()
            .map(|(id, name, created_at)| json!({
                "id": id, "name": name, "created_at": created_at
            }))
            .collect::<Vec<_>>()
    )))
}

async fn create_key(
    State(b): State<App>,
    Path(id): Path<String>,
    h: HeaderMap,
    Json(label): Json<Label>,
) -> Api<Response> {
    same_origin(&h)?;
    let (fp, _) = owner(&b, &id, &h).await?;
    let name = label.name.trim();
    if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Err(Code::BAD_REQUEST);
    }
    let key = format!("{:032x}", rand::random::<u128>());
    let token = format!("uk_{}", secret());
    let created_at: i64 = sqlx::query_scalar(
        "INSERT INTO ssh_sdk_keys(id,fingerprint,name,digest,created_at)
         SELECT ?,?,?,?,unixepoch() WHERE (SELECT count(*) FROM ssh_sdk_keys WHERE fingerprint=?)<20
         RETURNING created_at",
    )
    .bind(&key)
    .bind(&fp)
    .bind(name)
    .bind(hash(&token))
    .bind(&fp)
    .fetch_optional(db(&b)?)
    .await
    .map_err(sql_error)?
    .ok_or(Code::CONFLICT)?;
    Ok((
        Code::CREATED,
        response(json!({"id":key,"name":name,"created_at":created_at,"token":token})),
    )
        .into_response())
}

async fn revoke_key(
    State(b): State<App>,
    Path((id, key)): Path<(String, String)>,
    h: HeaderMap,
) -> Api<Code> {
    same_origin(&h)?;
    let (fp, _) = owner(&b, &id, &h).await?;
    let result = sqlx::query("DELETE FROM ssh_sdk_keys WHERE id=? AND fingerprint=?")
        .bind(key)
        .bind(fp)
        .execute(db(&b)?)
        .await
        .map_err(sql_error)?;
    if result.rows_affected() == 0 {
        return Err(Code::NOT_FOUND);
    }
    Ok(Code::NO_CONTENT)
}

fn sql_error(error: sqlx::Error) -> Code {
    tracing::warn!(%error, "sandbox SDK database operation failed");
    Code::SERVICE_UNAVAILABLE
}

async fn authenticate(b: &Backend, h: &HeaderMap) -> Api<(String, Vec<u8>)> {
    let token = h
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .filter(|value| {
            value.strip_prefix("uk_").is_some_and(|suffix| {
                suffix.len() == 64 && suffix.bytes().all(|c| c.is_ascii_hexdigit())
            })
        })
        .ok_or(Code::UNAUTHORIZED)?;
    let digest = hash(token);
    let fp = sqlx::query_scalar("SELECT fingerprint FROM ssh_sdk_keys WHERE digest=?")
        .bind(&digest)
        .fetch_optional(db(b)?)
        .await
        .map_err(sql_error)?
        .ok_or(Code::UNAUTHORIZED)?;
    Ok((fp, digest))
}

async fn sandboxes(State(b): State<App>, h: HeaderMap) -> Api<Response> {
    let (fp, _) = authenticate(&b, &h).await?;
    Ok(response(json!(inventory(&b, &fp).await?)))
}

async fn record(b: &App, fp: &str, key: &str) -> Api<Value> {
    let (_, usage) = machine(b, fp, key).await?;
    let name: Option<String> =
        sqlx::query_scalar("SELECT name FROM ssh_sdk_sandboxes WHERE owner=? AND fingerprint=?")
            .bind(key)
            .bind(fp)
            .fetch_optional(db(b)?)
            .await
            .map_err(sql_error)?;
    let (_, os) = accounts(b, fp)
        .await?
        .into_iter()
        .find(|(owner, _)| owner == key)
        .ok_or(Code::NOT_FOUND)?;
    if !usage["state"].is_string() {
        return Err(Code::NOT_FOUND);
    }
    Ok(sandbox_summary(key, &os, &usage, name.as_deref(), None))
}

async fn sandbox(State(b): State<App>, Path(key): Path<String>, h: HeaderMap) -> Api<Response> {
    let (fp, _) = authenticate(&b, &h).await?;
    Ok(response(record(&b, &fp, &key).await?))
}

async fn by_name(State(b): State<App>, Path(name): Path<String>, h: HeaderMap) -> Api<Response> {
    let (fp, _) = authenticate(&b, &h).await?;
    let key: String =
        sqlx::query_scalar("SELECT owner FROM ssh_sdk_sandboxes WHERE fingerprint=? AND name=?")
            .bind(&fp)
            .bind(name)
            .fetch_optional(db(&b)?)
            .await
            .map_err(sql_error)?
            .ok_or(Code::NOT_FOUND)?;
    Ok(response(record(&b, &fp, &key).await?))
}

#[derive(Deserialize)]
struct Create {
    name: String,
    os: Option<String>,
}

async fn create(
    State(b): State<App>,
    Extension(profiles): Extension<crate::Profiles>,
    h: HeaderMap,
    Json(input): Json<Create>,
) -> Api<Response> {
    let (fp, _) = authenticate(&b, &h).await?;
    let name = &input.name;
    if name.is_empty()
        || name.len() > 63
        || name.starts_with('-')
        || name.ends_with('-')
        || !name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    {
        return Err(Code::BAD_REQUEST);
    }
    let default_os = input.os.as_deref().unwrap_or("alpine");
    if !profiles.contains_key(default_os) {
        return Err(Code::BAD_REQUEST);
    }

    // Bound outstanding names too, including allocations waiting for a worker.
    let pending: Option<String> = sqlx::query_scalar(
        "INSERT INTO ssh_sdk_sandboxes(owner,fingerprint,name,guest)
         SELECT ?,?,?,? WHERE (SELECT count(*) FROM ssh_sdk_sandboxes WHERE fingerprint=?)<100
         ON CONFLICT(fingerprint,name) DO NOTHING RETURNING owner",
    )
    .bind(secret())
    .bind(&fp)
    .bind(name)
    .bind(default_os)
    .bind(&fp)
    .fetch_optional(db(&b)?)
    .await
    .map_err(sql_error)?;
    let (key, os): (String, String) =
        sqlx::query_as("SELECT owner,guest FROM ssh_sdk_sandboxes WHERE fingerprint=? AND name=?")
            .bind(&fp)
            .bind(name)
            .fetch_optional(db(&b)?)
            .await
            .map_err(sql_error)?
            .ok_or(Code::CONFLICT)?;
    if input.os.is_some_and(|requested| requested != os) {
        return Err(Code::CONFLICT);
    }
    let profile = profiles.get(&os).ok_or(Code::BAD_REQUEST)?;
    let _guard = b
        .state
        .sandbox_lock(&key)
        .await
        .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    let pool = db(&b)?;
    let still_named: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM ssh_sdk_sandboxes WHERE owner=?)")
            .bind(&key)
            .fetch_one(pool)
            .await
            .map_err(sql_error)?;
    if !still_named {
        return Err(Code::CONFLICT);
    }
    sqlx::query("INSERT OR IGNORE INTO ssh_guest_owners(owner,fingerprint,guest) VALUES(?,?,?)")
        .bind(&key)
        .bind(&fp)
        .bind(&os)
        .execute(pool)
        .await
        .map_err(sql_error)?;
    let worker = profile.place(&key, &fp).await.map_err(|error| {
        tracing::debug!(%error, "sandbox SDK placement unavailable");
        Code::SERVICE_UNAVAILABLE
    })?;
    let current = match usage(worker.clone(), key.clone()).await {
        Ok(value) if value["state"].is_string() => value,
        Ok(_) | Err(Code::NOT_FOUND) => {
            claimed_id(worker.clone(), key.clone()).await?;
            usage(worker, key.clone()).await?
        }
        Err(error) => return Err(error),
    };
    let status = if pending.is_some() {
        Code::CREATED
    } else {
        Code::OK
    };
    Ok((
        status,
        response(sandbox_summary(&key, &os, &current, Some(name), None)),
    )
        .into_response())
}

async fn remove(
    State(b): State<App>,
    Path((key, instance)): Path<(String, String)>,
    h: HeaderMap,
) -> Api<Code> {
    let (fp, _) = authenticate(&b, &h).await?;
    delete_guest(b, &fp, key, instance).await
}

async fn lifecycle(
    State(b): State<App>,
    Path((key, op)): Path<(String, String)>,
    h: HeaderMap,
) -> Api<Code> {
    let (fp, _) = authenticate(&b, &h).await?;
    guest_action(b, &fp, key, op).await
}

async fn pty(
    State(b): State<App>,
    Path(key): Path<String>,
    Query(size): Query<Size>,
    h: HeaderMap,
    ws: WebSocketUpgrade,
) -> Api<Response> {
    let (fp, digest) = authenticate(&b, &h).await?;
    if accounts(&b, &fp)
        .await?
        .iter()
        .any(|(owner, os)| owner == &key && os == "zircon")
    {
        return Err(Code::NOT_IMPLEMENTED);
    }
    let pool = db(&b)?.clone();
    let expiry = async move {
        let verify = async move {
            loop {
                tokio::time::sleep(Duration::from_secs(5)).await;
                let active = sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS(SELECT 1 FROM ssh_sdk_keys WHERE digest=?)",
                )
                .bind(&digest)
                .fetch_one(&pool)
                .await;
                if !matches!(active, Ok(true)) {
                    break;
                }
            }
        };
        let _ = tokio::time::timeout(Duration::from_secs(28800), verify).await;
    };
    relay_terminal(b, &fp, &key, size, ws, Some("sdk"), expiry).await
}

async fn exec(
    State(b): State<App>,
    Path(key): Path<String>,
    h: HeaderMap,
    Json(input): Json<Value>,
) -> Api<Response> {
    forward(b, key, h, "POST", "exec", None, Some(input)).await
}

#[derive(Deserialize)]
struct FilePath {
    path: String,
}

async fn read_file(
    State(b): State<App>,
    Path(key): Path<String>,
    h: HeaderMap,
    Query(file): Query<FilePath>,
) -> Api<Response> {
    forward(b, key, h, "GET", "files", Some(file.path), None).await
}

async fn write_file(
    State(b): State<App>,
    Path(key): Path<String>,
    h: HeaderMap,
    Query(file): Query<FilePath>,
    Json(input): Json<Value>,
) -> Api<Response> {
    forward(b, key, h, "PUT", "files", Some(file.path), Some(input)).await
}

async fn forward(
    b: App,
    key: String,
    h: HeaderMap,
    method: &str,
    op: &str,
    path: Option<String>,
    input: Option<Value>,
) -> Api<Response> {
    let (fp, _) = authenticate(&b, &h).await?;
    let (worker, current) = machine(&b, &fp, &key).await?;
    if current["state"] != "running" {
        return Err(Code::CONFLICT);
    }
    let mut url = worker
        .api
        .join(&format!(
            "/v1/machines/{}/{op}",
            machine_id(&worker, &key, &current).await?
        ))
        .map_err(|_| Code::BAD_GATEWAY)?;
    if let Some(path) = path {
        if path.is_empty() || path.len() > 4096 || path.contains('\0') {
            return Err(Code::BAD_REQUEST);
        }
        url.query_pairs_mut().append_pair("path", &path);
    }
    let method = method.to_owned();
    tokio::task::spawn_blocking(move || {
        let auth = format!("Bearer {}", worker.token);
        let timeout = Some(Duration::from_secs(135));
        let mut reply = match (method.as_str(), input) {
            ("POST", Some(input)) => worker
                .http
                .post(url.as_str())
                .header("Authorization", &auth)
                .config()
                .timeout_global(timeout)
                .build()
                .send_json(input),
            ("PUT", Some(input)) => worker
                .http
                .put(url.as_str())
                .header("Authorization", &auth)
                .config()
                .timeout_global(timeout)
                .build()
                .send_json(input),
            _ => worker
                .http
                .get(url.as_str())
                .header("Authorization", &auth)
                .config()
                .timeout_global(timeout)
                .build()
                .call(),
        }
        .map_err(|error| match error {
            ureq::Error::Timeout(_) => Code::GATEWAY_TIMEOUT,
            _ => Code::BAD_GATEWAY,
        })?;
        let status = Code::from_u16(reply.status().as_u16()).map_err(|_| Code::BAD_GATEWAY)?;
        if status == Code::NO_CONTENT {
            return Ok(status.into_response());
        }
        if status == Code::NOT_FOUND && !reply.headers().contains_key("x-unkernel-sdk") {
            return Err(Code::NOT_IMPLEMENTED);
        }
        if !status.is_success() {
            return Err(status);
        }
        let data = reply
            .body_mut()
            .with_config()
            .limit((14 * LIMIT) as u64)
            .read_json::<Value>()
            .map_err(|_| Code::BAD_GATEWAY)?;
        Ok((status, response(data)).into_response())
    })
    .await
    .map_err(|_| Code::BAD_GATEWAY)?
}
