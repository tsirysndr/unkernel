// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use super::{App, Error, Spec, Store, store::Status};
use anyhow::{Context, Result, ensure};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use serde::Deserialize;
use sqlx::SqlitePool;
use std::{fs, io::Read, os::unix::fs::MetadataExt, path::PathBuf};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Quota {
    guest: String,
    cpus: u32,
    memory_mib: u32,
    daily_seconds: u32,
    #[serde(default)]
    network: bool,
    template: PathBuf,
}

pub async fn migrate(db: &SqlitePool) -> Result<()> {
    sqlx::query("CREATE TABLE IF NOT EXISTS ssh_accounts(
        fingerprint TEXT PRIMARY KEY, machine_id INTEGER UNIQUE REFERENCES machines(id) ON DELETE SET NULL,
        guest TEXT NOT NULL, disk_bytes INTEGER NOT NULL, daily_seconds INTEGER NOT NULL, day INTEGER NOT NULL DEFAULT 0,
        used INTEGER NOT NULL DEFAULT 0)").execute(db).await?;
    sqlx::raw_sql("CREATE TABLE IF NOT EXISTS ssh_node (singleton INTEGER PRIMARY KEY CHECK(singleton=1), id TEXT NOT NULL);
        INSERT OR IGNORE INTO ssh_node VALUES(1, lower(hex(randomblob(16))));").execute(db).await?;
    Ok(())
}

async fn node_id(store: &Store) -> Result<String, Error> {
    Ok(sqlx::query_scalar("SELECT id FROM ssh_node")
        .fetch_one(&store.db)
        .await
        .map_err(anyhow::Error::from)?)
}

pub(crate) async fn inventory(State(app): State<App>) -> Result<Json<serde_json::Value>, Error> {
    let store = app.lock().await;
    let keys: Vec<String> = sqlx::query_scalar("SELECT fingerprint FROM ssh_accounts")
        .fetch_all(&store.db)
        .await
        .map_err(anyhow::Error::from)?;
    Ok(Json(
        serde_json::json!({"id":node_id(&store).await?, "keys":keys}),
    ))
}

pub(crate) async fn admission(
    State(app): State<App>,
    Json(q): Json<Quota>,
) -> Result<Json<String>, Error> {
    let store = app.lock().await;
    store.available()?;
    let (_, bytes) = q.disk()?;
    capacity(&store, q.cpus, q.memory_mib, bytes).await?;
    Ok(Json(node_id(&store).await?))
}

impl Quota {
    fn disk(&self) -> Result<(PathBuf, u64), Error> {
        match self.guest.as_str() {
            "alpine" | "debian" => {
                let template = self
                    .template
                    .canonicalize()
                    .context("resolve SSH data disk template")?;
                let size = disk_size(&template)?;
                Ok((template, size))
            }
            os @ ("freebsd" | "openbsd" | "netbsd" | "xnu") => {
                let name = if os == "xnu" {
                    "root-apfs.img".into()
                } else {
                    format!("{os}.img")
                };
                let base = PathBuf::from("vendor/build").join(os).join(name);
                let size = fs::metadata(&base)
                    .with_context(|| format!("read {} guest disk", base.display()))?
                    .len();
                Ok((base, size))
            }
            _ => Err(Error::bad("unsupported SSH guest")),
        }
    }
}

fn full(resource: &str) -> Error {
    Error(
        StatusCode::TOO_MANY_REQUESTS,
        format!("resource limit reached: {resource}"),
    )
}

pub async fn charge(db: &SqlitePool, id: i64, seconds: i64) -> Result<(), Error> {
    // Reserve the next second before the guest can spend it, including on restart.
    let mut tx = db.begin().await.map_err(anyhow::Error::from)?;
    let (now, day, used, limit): (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT unixepoch(), day, used, daily_seconds FROM ssh_accounts WHERE machine_id=?",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await
    .map_err(anyhow::Error::from)?;
    let today = now / 86_400;
    let remaining = if day == today { limit - used } else { limit };
    let seconds = seconds.min(1 + now % 86_400);
    sqlx::query("UPDATE ssh_accounts SET used=?, day=? WHERE machine_id=?")
        .bind(limit - (remaining - seconds).max(0))
        .bind(today)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(anyhow::Error::from)?;
    tx.commit().await.map_err(anyhow::Error::from)?;
    if seconds > remaining {
        return Err(full("daily running time"));
    }
    Ok(())
}

pub(crate) async fn usage(
    State(app): State<App>,
    Path(key): Path<String>,
) -> Result<Json<serde_json::Value>, Error> {
    let store = app.lock().await;
    let (remaining, state): (i64, Option<String>) = sqlx::query_as(
        "SELECT daily_seconds - CASE WHEN day=unixepoch()/86400 THEN used ELSE 0 END, state
         FROM ssh_accounts LEFT JOIN machines ON id=machine_id WHERE fingerprint=?",
    )
    .bind(key)
    .fetch_optional(&store.db)
    .await
    .map_err(anyhow::Error::from)?
    .ok_or_else(Error::missing)?;
    Ok(Json(
        serde_json::json!({"remaining_seconds":remaining,"state":state}),
    ))
}

fn disk_size(template: &std::path::Path) -> Result<u64> {
    let mut header = [0; 16];
    let mut file = fs::File::open(template).context("open SSH data disk template")?;
    file.read_exact(&mut header)?;
    if header.starts_with(&[0x1f, 0x8b]) {
        use std::io::Seek;
        file.rewind()?;
        flate2::read::GzDecoder::new(file).read_exact(&mut header)?;
    }
    ensure!(
        &header[..8] == b"KWSPARS1",
        "invalid SSH data disk template"
    );
    let size = u64::from_le_bytes(header[8..].try_into()?);
    ensure!(size > 0 && size <= i64::MAX as u64, "invalid SSH disk size");
    Ok(size)
}

async fn capacity(store: &Store, cpus: u32, memory: u32, new_disk: u64) -> Result<(), Error> {
    let active = store
        .machines
        .values()
        .filter(|m| m.live.is_some())
        .filter_map(|m| m.status.metadata.as_ref());
    let (reserved_cpu, reserved_mem) = active.fold((0u64, 0u64), |(c, m), guest| {
        (
            c + u64::from(guest.cpus),
            m + u64::from(guest.memory_mib.unwrap_or(0)) * 1024 * 1024,
        )
    });
    let cores = std::thread::available_parallelism()
        .map_err(anyhow::Error::from)?
        .get() as u64;
    if reserved_cpu + u64::from(cpus) > cores {
        return Err(full("vCPUs"));
    }
    let mut system = sysinfo::System::new();
    system.refresh_memory();
    let mut available = system.available_memory();
    if let Some(limits) = system.cgroup_limits() {
        available = available.min(limits.free_memory)
    }
    if available.saturating_sub(reserved_mem) < u64::from(memory) * 1024 * 1024 {
        return Err(full("memory"));
    }
    let stat = rustix::fs::statvfs(&store.locks).map_err(anyhow::Error::from)?;
    let mut free = (stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64);
    for (key, size, guest) in sqlx::query_as::<_, (String, i64, String)>(
        "SELECT fingerprint,disk_bytes,guest FROM ssh_accounts",
    )
    .fetch_all(&store.db)
    .await
    .map_err(anyhow::Error::from)?
    {
        let path = store.locks.join(format!("ssh-{key}.img"));
        let allocated = match fs::metadata(path) {
            // A copied BSD or XNU root may share physical extents with the base.
            // Only credit blocks known to belong exclusively to the data disk.
            Ok(meta) if matches!(guest.as_str(), "alpine" | "debian") => {
                meta.blocks().saturating_mul(512)
            }
            Ok(_) => 0,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
            Err(e) => return Err(anyhow::Error::from(e).into()),
        };
        let outstanding = (size as u64).saturating_sub(allocated);
        if outstanding > free {
            return Err(full("disk space"));
        }
        free -= outstanding;
    }
    if new_disk > free {
        return Err(full("disk space"));
    }
    Ok(())
}

pub(crate) async fn connect(
    State(app): State<App>,
    Path(key): Path<String>,
    headers: axum::http::HeaderMap,
    Json(q): Json<Quota>,
) -> Result<Json<Status>, Error> {
    if key.len() != 64
        || !key
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        || q.cpus == 0
        || q.memory_mib == 0
        || !(1..=86400).contains(&q.daily_seconds)
    {
        return Err(Error::bad("invalid SSH fingerprint or quota"));
    }
    let mut store = app.lock().await;
    store.available()?;
    if let Some(expected) = headers.get("x-unkernel-node") {
        if expected.as_bytes() != node_id(&store).await?.as_bytes() {
            return Err(Error::conflict(
                "worker identity changed; check the machine database",
            ));
        }
    }
    let account = sqlx::query_as::<_, (Option<i64>, i64, String)>(
        "SELECT machine_id,disk_bytes,guest FROM ssh_accounts WHERE fingerprint=?",
    )
    .bind(&key)
    .fetch_optional(&store.db)
    .await
    .map_err(anyhow::Error::from)?;
    let id = if let Some((Some(id), _, _)) = account {
        let machine = store.machines.get(&id).ok_or_else(Error::missing)?;
        if machine.live.is_some() {
            if machine.status.state != "running" {
                return Err(Error::conflict("machine is not ready"));
            }
            return Ok(Json(machine.status()));
        }
        let meta = machine
            .status
            .metadata
            .as_ref()
            .context("missing machine profile")?;
        capacity(
            &store,
            meta.cpus,
            meta.memory_mib.context("missing machine memory")?,
            0,
        )
        .await?;
        id
    } else {
        let target = store.locks.join(format!("ssh-{key}.img"));
        let mut args = vec![
            format!("--cpus={}", q.cpus),
            format!("--mem={}", q.memory_mib),
            "--persist-disks".into(),
            if q.network {
                "--net=user"
            } else {
                "--net=none"
            }
            .into(),
        ];
        let (base, size) = q.disk()?;
        if matches!(q.guest.as_str(), "alpine" | "debian") {
            args.extend([
                "--os=linux".into(),
                format!("--distro={}", q.guest),
                format!("--data={}", target.display()),
                format!("--data-template={}", base.display()),
            ]);
        } else {
            args.extend([
                format!("--os={}", q.guest),
                format!("--private-root-copy={}", target.display()),
            ]);
        }
        if account
            .as_ref()
            .is_some_and(|(_, old, guest)| *old as u64 != size || guest != &q.guest)
        {
            return Err(Error::conflict(
                "guest profile differs from the key's existing disk",
            ));
        }
        capacity(
            &store,
            q.cpus,
            q.memory_mib,
            if account.is_some() { 0 } else { size },
        )
        .await?;
        let spec = Spec {
            command: "boot".into(),
            args,
            options: Default::default(),
            cwd: None,
        };
        let status = store
            .create(spec, None, Some((&key, &q.guest, size, q.daily_seconds)))
            .await?;
        store.resolve(&status.id)?
    };
    let Store {
        machines,
        db,
        locks,
        ..
    } = &mut *store;
    let machine = machines.get_mut(&id).ok_or_else(Error::missing)?;
    machine.start(db, locks).await?;
    Ok(Json(machine.status()))
}
