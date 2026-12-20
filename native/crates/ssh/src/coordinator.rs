// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use super::Backend;
use anyhow::{Context, Result, ensure};
use axum::{
    Json, Router,
    extract::{Request, State},
    http::StatusCode,
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::post,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use subtle::ConstantTimeEq;
use url::Url;

fn token() -> Result<String> {
    let value = std::env::var("UNKERNEL_CLUSTER_TOKEN")
        .context("set UNKERNEL_CLUSTER_TOKEN on each gateway")?;
    ensure!(
        !value.is_empty() && value.bytes().all(|b| b.is_ascii_graphic()),
        "invalid cluster token"
    );
    Ok(value)
}

#[derive(Clone)]
pub struct Remote {
    url: Url,
    token: String,
    http: ureq::Agent,
}

impl Remote {
    pub fn new(url: Url) -> Result<Self> {
        ensure!(
            matches!(url.scheme(), "http" | "https")
                && url.path() == "/"
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "expected an HTTP(S) coordinator origin"
        );
        Ok(Self {
            url,
            token: token()?,
            http: ureq::Agent::config_builder()
                .max_redirects(0)
                .timeout_global(Some(Duration::from_secs(15)))
                .http_status_as_error(false)
                .build()
                .new_agent(),
        })
    }

    pub async fn call<T: DeserializeOwned + Send + 'static>(
        &self,
        operation: &str,
        body: serde_json::Value,
    ) -> Result<T> {
        let operation_long = operation == "relocate";
        let remote = self.clone();
        let url = self.url.join(&format!("/v1/cluster/{operation}"))?;
        tokio::task::spawn_blocking(move || {
            let mut response = remote
                .http
                .post(url.as_str())
                .header("Authorization", format!("Bearer {}", remote.token))
                .config()
                .timeout_global(Some(Duration::from_secs(if operation_long {
                    3600
                } else {
                    15
                })))
                .build()
                .send_json(&body)
                .context("SSH coordinator unavailable")?;
            if response.status() == 504 {
                anyhow::bail!(super::WORKER_SLOW);
            }
            if response.status() == 503 {
                anyhow::bail!(super::WORKER_UNAVAILABLE);
            }
            if response.status() == 429 {
                let message = response
                    .body_mut()
                    .read_json::<String>()
                    .unwrap_or_else(|_| {
                        "resource limit reached: no reachable worker can admit this guest".into()
                    });
                anyhow::bail!("{message}");
            }
            ensure!(
                response.status().is_success(),
                "SSH coordinator returned HTTP {}",
                response.status()
            );
            Ok(response.body_mut().read_json()?)
        })
        .await?
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Route {
    pub api: Url,
    pub token: String,
    pub node_id: Option<String>,
    pub quota: serde_json::Value,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Event {
    pub connection: String,
    pub peer: SocketAddr,
    pub event: String,
    pub key: Option<String>,
    pub machine: Option<String>,
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub public_key: Option<String>,
}
impl Event {
    pub async fn write(&self, db: &sqlx::SqlitePool) -> Result<()> {
        if let Some(value) = &self.public_key {
            ensure!(
                self.event == "machine_assigned" && self.machine.is_some(),
                "unexpected client key"
            );
            let mut key = russh::keys::PublicKey::from_openssh(value)?;
            key.set_comment("");
            let fingerprint: String = key
                .fingerprint(russh::keys::HashAlg::Sha256)
                .as_bytes()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            ensure!(
                self.key.as_ref() == Some(&fingerprint),
                "client key fingerprint mismatch"
            );
            sqlx::query("INSERT INTO ssh_client_keys(fingerprint,public_key) VALUES(?,?) ON CONFLICT(fingerprint) DO NOTHING")
                .bind(fingerprint).bind(key.to_openssh()?).execute(db).await?;
        }
        sqlx::query("INSERT INTO ssh_events(connection,peer,event,fingerprint,machine_id,reason) VALUES(?,?,?,?,?,?)")
            .bind(&self.connection).bind(self.peer.to_string()).bind(&self.event).bind(&self.key).bind(&self.machine).bind(&self.reason)
            .execute(db).await.context("write SSH gateway event")?;
        Ok(())
    }
}

#[derive(Clone)]
struct Coordinator {
    profiles: super::Profiles,
    backend: Arc<Backend>,
    connections: u32,
}
#[derive(Deserialize)]
struct Admission {
    scope: String,
    subject: String,
}

fn internal(e: anyhow::Error) -> StatusCode {
    tracing::error!(error=%e,"cluster operation failed");
    StatusCode::INTERNAL_SERVER_ERROR
}

async fn branch_login(State(c): State<Coordinator>, Json([fp,login]): Json<[String;2]>) -> Result<Json<Option<(String,String)>>,StatusCode> {
    c.backend.state.branch_login(&fp,&login).await.map(Json).map_err(internal)
}

async fn rex_name(
    State(c): State<Coordinator>,
    Json(machine): Json<String>,
) -> Result<Json<String>, StatusCode> {
    c.backend
        .state
        .rex_name(&machine)
        .await
        .map(Json)
        .map_err(internal)
}

async fn rex_host(
    State(c): State<Coordinator>,
    Json([owner, candidate]): Json<[String; 2]>,
) -> Result<Json<String>, StatusCode> {
    c.backend
        .state
        .rex_host(&owner, &candidate)
        .await
        .map(Json)
        .map_err(internal)
}

#[derive(Deserialize)]
struct Automatic {
    guest: String,
    owner: String,
    node: Option<String>,
    claim: bool,
    #[serde(default)]
    wake: bool,
    instance: Option<String>,
}

async fn automatic(
    State(c): State<Coordinator>,
    Json(a): Json<Automatic>,
) -> Result<Json<Result<String, String>>, StatusCode> {
    if a.owner.len() != 64 || !a.owner.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let profile = c.profiles.get(&a.guest).ok_or(StatusCode::BAD_REQUEST)?;
    let worker = profile
        .assigned(&a.owner)
        .await
        .map_err(internal)?
        .ok_or(StatusCode::CONFLICT)?;
    if worker.node_id != a.node {
        return Err(StatusCode::CONFLICT);
    }
    let worker = match a.instance {
        Some(instance) => {
            if instance.len() != 64 || !instance.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(StatusCode::BAD_REQUEST);
            }
            let mut branch = (*worker).clone();
            branch.branch_target = Some((a.owner.clone(), instance));
            Arc::new(branch)
        }
        None => worker,
    };
    Ok(Json(
        worker
            .automatic_with_wake(&a.owner, a.claim, a.wake)
            .await
            .map_err(|e| e.to_string()),
    ))
}

async fn admit(
    State(c): State<Coordinator>,
    Json(a): Json<Admission>,
) -> Result<Json<bool>, StatusCode> {
    let limit = match a.scope.as_str() {
        "ip" => c.connections,
        "key" | "shell" | "herdr" | "rex" => c.backend.shells_per_minute,
        "ip_notice" => 1,
        _ => return Err(StatusCode::BAD_REQUEST),
    };
    c.backend
        .state
        .admit(&a.scope, &a.subject, limit)
        .await
        .map(Json)
        .map_err(internal)
}

async fn place(
    State(c): State<Coordinator>,
    Json(body): Json<serde_json::Value>,
) -> Result<impl IntoResponse, Response> {
    let (key, backend) = if let Some(key) = body.as_str() {
        (key, &c.backend)
    } else {
        let invalid = || StatusCode::BAD_REQUEST.into_response();
        let fp = body["fingerprint"].as_str().ok_or_else(invalid)?;
        let guest = body["guest"].as_str().ok_or_else(invalid)?;
        let key = body["key"].as_str().ok_or_else(invalid)?;
        if fp.len() != 64
            || !fp
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(invalid());
        }
        let backend = c.profiles.get(guest).ok_or_else(invalid)?;
        if key != fp {
            if key != format!("{:x}", Sha256::digest(format!("unkernel:ssh:{guest}:{fp}"))) {
                return Err(invalid());
            }
            sqlx::query(
                "INSERT OR IGNORE INTO ssh_guest_owners(owner,fingerprint,guest) VALUES(?,?,?)",
            )
            .bind(key)
            .bind(fp)
            .bind(guest)
            .execute(
                c.backend
                    .state
                    .db()
                    .map_err(|e| internal(e).into_response())?,
            )
            .await
            .map_err(|e| internal(e.into()).into_response())?;
        }
        (key, backend)
    };
    if key.len() != 64
        || !key
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    let route = backend.place_local(key).await.map_err(|e| {
        if e.to_string() == super::WORKER_SLOW {
            (StatusCode::GATEWAY_TIMEOUT, Json(e.to_string())).into_response()
        } else if e.to_string() == super::WORKER_UNAVAILABLE {
            (StatusCode::SERVICE_UNAVAILABLE, Json(e.to_string())).into_response()
        } else if e.to_string().starts_with("resource limit reached:")
            || e.to_string().contains("worker is unavailable;")
        {
            (StatusCode::TOO_MANY_REQUESTS, Json(e.to_string())).into_response()
        } else {
            internal(e).into_response()
        }
    })?;
    Ok((
        [("cache-control", "no-store")],
        Json(Route {
            api: route.api.clone(),
            token: route.token.clone(),
            node_id: route.node_id.clone(),
            quota: route.quota.clone(),
        }),
    ))
}

async fn relocate(
    State(c): State<Coordinator>,
    Json(r): Json<super::relocation::Retry>,
) -> Result<Json<Route>, Response> {
    if r.key.len() != 64
        || !r
            .key
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    let profile = c
        .profiles
        .get(&r.guest)
        .ok_or_else(|| StatusCode::BAD_REQUEST.into_response())?;
    let route = profile.overflow(&r.key, &r.from).await.map_err(|e| {
        let message = e.to_string();
        if message.starts_with("resource limit reached:")
            || message.contains("worker is unavailable;")
        {
            (StatusCode::TOO_MANY_REQUESTS, Json(message)).into_response()
        } else {
            internal(e).into_response()
        }
    })?;
    Ok(Json(Route {
        api: route.api.clone(),
        node_id: route.node_id.clone(),
        token: route.token.clone(),
        quota: route.quota.clone(),
    }))
}

async fn event(
    State(c): State<Coordinator>,
    Json(event): Json<Event>,
) -> Result<Json<()>, StatusCode> {
    event
        .write(c.backend.state.db().map_err(internal)?)
        .await
        .map(Json)
        .map_err(internal)
}

pub(super) async fn auth(State(hash): State<[u8; 32]>, req: Request, next: Next) -> Response {
    let valid = req
        .headers()
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .is_some_and(|s| bool::from(hash.ct_eq(&Sha256::digest(s.as_bytes()))));
    if valid {
        next.run(req).await
    } else {
        StatusCode::UNAUTHORIZED.into_response()
    }
}

pub(super) async fn listen(
    addr: SocketAddr,
    backend: Arc<Backend>,
    profiles: super::Profiles,
    connections: u32,
) -> Result<()> {
    let hash: [u8; 32] = Sha256::digest(token()?.as_bytes()).into();
    let app = Router::new()
        .route("/v1/cluster/branch-login", post(branch_login))
        .route("/v1/cluster/rex-name", post(rex_name))
        .route("/v1/cluster/rex-host", post(rex_host))
        .route("/v1/cluster/automatic", post(automatic))
        .route("/v1/cluster/admit", post(admit))
        .route("/v1/cluster/place", post(place))
        .route("/v1/cluster/event", post(event))
        .route("/v1/cluster/relocate", post(relocate))
        .layer(axum::extract::DefaultBodyLimit::max(8192))
        .layer(middleware::from_fn_with_state(hash, auth))
        .with_state(Coordinator {
            backend,
            profiles,
            connections,
        });
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!(listen=%listener.local_addr()?,"cluster coordinator listening");
    tokio::spawn(async move {
        if let Err(error) = axum::serve(listener, app).await {
            tracing::error!(%error,"cluster coordinator stopped");
        }
    });
    Ok(())
}
