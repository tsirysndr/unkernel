// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use super::{App, Error, Spec, Store, ssh};
use anyhow::{Context, Result, ensure};
use axum::{
    Json,
    extract::{Path, State},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{Row, SqlitePool};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{FileExt, OpenOptionsExt},
    path::PathBuf,
};

const BLOCK: u64 = 8 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct Guest {
    spec: Spec,
    guest: String,
    name: String,
    id: String,
    cpus: u32,
    memory: u32,
    reservation: i64,
    daily: i64,
    day: i64,
    used: i64,
    bytes: u64,
    has_disk: bool,
    base_hash: Option<String>,
}

pub(super) async fn migrate(db: &SqlitePool) -> Result<()> {
    sqlx::raw_sql("CREATE TABLE IF NOT EXISTS ssh_relocations(
      transfer TEXT PRIMARY KEY, owner TEXT NOT NULL, phase TEXT NOT NULL, manifest TEXT NOT NULL,
      path TEXT NOT NULL, cursor INTEGER NOT NULL DEFAULT 0);
      CREATE UNIQUE INDEX IF NOT EXISTS ssh_relocations_active ON ssh_relocations(owner) WHERE phase IN ('sending','receiving');
      CREATE TABLE IF NOT EXISTS ssh_departed(owner TEXT PRIMARY KEY);").execute(db).await?;
    Ok(())
}

pub(super) async fn available(db: &SqlitePool, key: &str) -> Result<(), Error> {
    let held:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM ssh_relocations WHERE owner=? AND phase IN ('sending','receiving')) OR EXISTS(SELECT 1 FROM ssh_departed WHERE owner=?)")
        .bind(key).bind(key).fetch_one(db).await.map_err(anyhow::Error::from)?;
    if held {
        return Err(Error::conflict(
            "machine placement is changing; reconnect to its gateway",
        ));
    }
    Ok(())
}

pub(super) async fn editable(db: &SqlitePool, id: i64) -> Result<(), Error> {
    if let Some(key) =
        sqlx::query_scalar::<_, String>("SELECT fingerprint FROM ssh_accounts WHERE machine_id=?")
            .bind(id)
            .fetch_optional(db)
            .await
            .map_err(anyhow::Error::from)?
    {
        available(db, &key).await?;
    }
    Ok(())
}

fn disk_arg(s: &str) -> bool {
    s.starts_with("--data=") || s.starts_with("--private-root-copy=")
}
fn path_for(spec: &Spec, store: &Store) -> Result<PathBuf> {
    let args: Vec<_> = spec.args.iter().filter(|a| disk_arg(a)).collect();
    ensure!(args.len() == 1, "expected one managed private disk");
    let p = PathBuf::from(args[0].split_once('=').unwrap().1);
    ensure!(
        p.parent() == Some(&store.locks),
        "disk is outside worker storage"
    );
    Ok(p)
}

// Linux stores overlay changes against an EROFS base. Other materialized
// root disks are complete images; XNU also uses the base volume UUID at boot.
async fn base_hash(guest: &str, has_disk: bool) -> Result<Option<String>> {
    let base = PathBuf::from("vendor/build");
    let path = match guest {
        guest if crate::LINUX_DISTROS.contains(&guest) => base.join("distro").join(format!("{guest}.erofs")),
        "zircon" if has_disk => return Ok(None),
        "zircon" => base.join("zircon/debian.zbi"),
        "xnu" if has_disk => base.join("xnu/root-apfs.img.uuid"),
        "xnu" => base.join("xnu/root-apfs.img"),
        "freebsd" | "netbsd" | "openbsd" if !has_disk => {
            base.join(guest).join(format!("{guest}.img"))
        }
        "freebsd" | "netbsd" | "openbsd" => return Ok(None),
        _ => anyhow::bail!("unsupported guest profile"),
    };
    tokio::task::spawn_blocking(move || {
        let mut file = File::open(path)?;
        let mut hash = Sha256::new();
        std::io::copy(&mut file, &mut hash)?;
        Ok(Some(format!("{:x}", hash.finalize())))
    })
    .await?
}

async fn export(store: &Store, key: &str) -> Result<Option<Guest>> {
    let Some(row)=sqlx::query("SELECT machine_id,guest,disk_bytes,daily_seconds,day,used FROM ssh_accounts WHERE fingerprint=?")
        .bind(key).fetch_optional(&store.db).await? else{return Ok(None)};
    let id: i64 = row
        .try_get::<Option<i64>, _>("machine_id")?
        .context("account with detached disk cannot be moved")?;
    let machine = store.machines.get(&id).context("missing machine")?;
    ensure!(machine.live.is_none(), "machine is active");
    ensure!(machine.status.parent_id.is_none(), "moving an SSH branch between workers is unsupported");
    let spec = machine.spec.clone();
    ensure!(
        spec.command == "boot"
            && spec.cwd.as_deref() == Some(std::env::current_dir()?.as_path())
            && spec.args.iter().all(|a| [
                "--cpus=",
                "--mem=",
                "--net=",
                "--os=",
                "--distro=",
                "--data=",
                "--data-template=",
                "--private-root-copy="
            ]
            .iter()
            .any(|opt| a.starts_with(opt))
                || a == "--persist-disks"),
        "machine has worker-specific options"
    );
    let path = path_for(&spec, store)?;
    let disk = match std::fs::symlink_metadata(&path) {
        Ok(m) => {
            ensure!(m.is_file(), "private disk must be a regular file");
            Some(m.len())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && machine.status.state == "created" => {
            None
        }
        Err(e) => return Err(e.into()),
    };
    let meta = machine
        .status
        .metadata
        .as_ref()
        .context("missing machine metadata")?;
    let reservation: i64 = row.try_get("disk_bytes")?;
    ensure!(
        disk.is_none_or(|n| n == reservation as u64),
        "private disk size differs from reservation"
    );
    let guest: String = row.try_get("guest")?;
    Ok(Some(Guest {
        base_hash: base_hash(&guest, disk.is_some()).await?,
        guest,
        spec,
        id: machine.status.id.clone(),
        name: machine.status.name.clone(),
        cpus: meta.cpus,
        memory: meta.memory_mib.context("missing memory size")?,
        reservation,
        daily: row.try_get("daily_seconds")?,
        day: row.try_get("day")?,
        used: row.try_get("used")?,
        bytes: disk.unwrap_or(0),
        has_disk: disk.is_some(),
    }))
}

#[derive(Deserialize)]
pub(super) struct Request {
    node: String,
    #[serde(default)]
    manifest: Value,
    #[serde(default)]
    offset: u64,
    #[serde(default)]
    data: String,
    #[serde(default)]
    hash: String,
    template: Option<PathBuf>,
}

fn encode(path: PathBuf, offset: u64, total: u64) -> Result<Value> {
    ensure!(offset < total && offset % BLOCK == 0, "invalid disk offset");
    let mut data = vec![0; BLOCK.min(total - offset) as usize];
    File::open(path)?.read_exact_at(&mut data, offset)?;
    let hash = format!("{:x}", Sha256::digest(&data));
    let packed = if data.iter().all(|b| *b == 0) {
        String::new()
    } else {
        let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
        gz.write_all(&data)?;
        STANDARD.encode(gz.finish()?)
    };
    Ok(json!({"data":packed,"hash":hash,"offset":offset}))
}
fn decode(req: &Request, path: PathBuf, total: u64) -> Result<u64> {
    ensure!(
        req.offset < total && req.offset % BLOCK == 0,
        "invalid disk offset"
    );
    let n = BLOCK.min(total - req.offset);
    let mut buf = Vec::new();
    if req.data.is_empty() {
        buf.resize(n as usize, 0)
    } else {
        let packed = STANDARD.decode(&req.data)?;
        GzDecoder::new(&packed[..])
            .take(n + 1)
            .read_to_end(&mut buf)?;
    }
    ensure!(
        buf.len() == n as usize && req.hash == format!("{:x}", Sha256::digest(&buf)),
        "private disk block checksum mismatch"
    );
    if !req.data.is_empty() {
        let f = OpenOptions::new().write(true).open(path)?;
        f.write_all_at(&buf, req.offset)?;
        f.sync_data()?;
    }
    Ok(req.offset + n)
}

pub(super) async fn handle(
    State(app): State<App>,
    Path((key, id, op)): Path<(String, String, String)>,
    Json(req): Json<Request>,
) -> Result<Json<Value>, Error> {
    if ![&key, &id].iter().all(|s| {
        s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }) {
        return Err(Error::bad("invalid transfer identity"));
    }
    let mut store = app.lock().await;
    store.available()?;
    if store.bsdkrun { return Err(Error::bad("relocation is unavailable on bsdkrun")); }
    if ssh::node_id(&store).await? != req.node {
        return Err(Error::conflict("worker database identity mismatch"));
    }
    let db = store.db.clone();
    let row = sqlx::query_as::<_, (String, String, String, i64)>(
        "SELECT phase,manifest,path,cursor FROM ssh_relocations WHERE owner=? AND transfer=?",
    )
    .bind(&key)
    .bind(&id)
    .fetch_optional(&db)
    .await
    .map_err(anyhow::Error::from)?;
    if op == "preview" {
        return Ok(Json(
            serde_json::to_value(export(&store, &key).await?).map_err(anyhow::Error::from)?,
        ));
    }
    // Mark a refused destination before releasing the sender. A late retry of
    // this transfer ID cannot install anything after cancellation.
    if op == "cancel" && row.is_none() {
        sqlx::query("INSERT INTO ssh_relocations(transfer,owner,phase,manifest,path) VALUES(?,?,'cancelled','null','')")
            .bind(&id).bind(&key).execute(&db).await.map_err(anyhow::Error::from)?;
        return Ok(Json(json!(true)));
    }
    if op == "export" && row.is_none() {
        available(&db, &key).await?;
        let guest = export(&store, &key).await?;
        let path = guest
            .as_ref()
            .map(|g| path_for(&g.spec, &store))
            .transpose()?
            .unwrap_or_default();
        let manifest = serde_json::to_value(guest).map_err(anyhow::Error::from)?;
        sqlx::query("INSERT INTO ssh_relocations(transfer,owner,phase,manifest,path) VALUES(?,?,'sending',?,?)")
            .bind(&id).bind(&key).bind(manifest.to_string()).bind(path.to_string_lossy().as_ref()).execute(&db).await.map_err(anyhow::Error::from)?;
        return Ok(Json(manifest));
    }
    if op == "prepare" && row.is_none() {
        let existing: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM ssh_accounts WHERE fingerprint=?)")
                .bind(&key)
                .fetch_one(&db)
                .await
                .map_err(anyhow::Error::from)?;
        if existing {
            return Err(Error::conflict("destination already owns this guest"));
        }
        let guest: Option<Guest> =
            serde_json::from_value(req.manifest.clone()).map_err(anyhow::Error::from)?;
        let path = store.locks.join(format!("incoming-{key}-{id}.img"));
        if let Some(g) = &guest {
            if g.reservation < 0 || g.bytes > g.reservation as u64 {
                return Err(Error::bad("invalid disk reservation"));
            }
            ssh::capacity(&store, g.cpus, g.memory, g.reservation as u64).await?;
            if base_hash(&g.guest, g.has_disk).await? != g.base_hash {
                return Err(Error::conflict(
                    "destination base image differs from original guest",
                ));
            }
            let collision:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM machines WHERE name=?) OR EXISTS(SELECT 1 FROM machines JOIN machine_ids ON row_id=id WHERE substr(public_id,1,12)=substr(?,1,12))")
                .bind(&g.name).bind(&g.id).fetch_one(&db).await.map_err(anyhow::Error::from)?;
            if collision {
                return Err(Error::conflict("destination machine identity collision"));
            }
            if g.has_disk {
                // The path is unique to this transfer. A crash before the journal insert can leave an empty staging file.
                let file = OpenOptions::new()
                    .create(true)
                    .truncate(true)
                    .write(true)
                    .mode(0o600)
                    .open(&path)
                    .map_err(anyhow::Error::from)?;
                file.set_len(g.bytes).map_err(anyhow::Error::from)?;
                file.sync_all().map_err(anyhow::Error::from)?;
                File::open(&store.locks)
                    .and_then(|d| d.sync_all())
                    .map_err(anyhow::Error::from)?;
            }
        }
        sqlx::query("INSERT INTO ssh_relocations(transfer,owner,phase,manifest,path) VALUES(?,?,'receiving',?,?)")
            .bind(&id).bind(&key).bind(req.manifest.to_string()).bind(path.to_string_lossy().as_ref()).execute(&db).await.map_err(anyhow::Error::from)?;
        return Ok(Json(json!(0)));
    }
    let (phase, manifest, path, cursor) = row.ok_or_else(Error::missing)?;
    let guest: Option<Guest> = serde_json::from_str(&manifest).map_err(anyhow::Error::from)?;
    let size = guest.as_ref().map_or(0, |g| g.bytes);
    let result = match (op.as_str(), phase.as_str()) {
        ("export", "sending" | "retired") => {
            serde_json::to_value(&guest).map_err(anyhow::Error::from)?
        }
        ("prepare", "receiving" | "installed") => json!(cursor),
        ("read", "sending") => {
            drop(store);
            tokio::task::spawn_blocking(move || encode(path.into(), req.offset, size))
                .await
                .map_err(anyhow::Error::from)??
        }
        ("write", "receiving") => {
            if cursor as u64 != req.offset {
                return Err(Error::conflict("private disk cursor changed"));
            }
            // Keep concurrent retries from writing the same file while it is being installed.
            let next = tokio::task::spawn_blocking(move || decode(&req, path.into(), size))
                .await
                .map_err(anyhow::Error::from)??;
            sqlx::query("UPDATE ssh_relocations SET cursor=? WHERE transfer=?")
                .bind(next as i64)
                .bind(&id)
                .execute(&db)
                .await
                .map_err(anyhow::Error::from)?;
            json!(next)
        }
        ("install", "receiving") => {
            if cursor as u64 != size {
                return Err(Error::conflict("incomplete private disk"));
            }
            if let Some(mut g) = guest {
                g.spec.cwd = None;
                let private = PathBuf::from(&path);
                for arg in &mut g.spec.args {
                    if disk_arg(arg) {
                        *arg = format!("{}={}", arg.split_once('=').unwrap().0, private.display())
                    }
                    if arg.starts_with("--data-template=") {
                        let template = req
                            .template
                            .as_deref()
                            .ok_or_else(|| Error::bad("missing data template"))?
                            .canonicalize()
                            .map_err(anyhow::Error::from)?;
                        *arg = format!("--data-template={}", template.display())
                    }
                }
                store
                    .install_relocated(
                        &key,
                        &id,
                        g.spec,
                        &g.id,
                        &g.name,
                        &g.guest,
                        g.reservation,
                        g.daily,
                        g.day,
                        g.used,
                    )
                    .await?;
            } else {
                let mut tx = db.begin().await.map_err(anyhow::Error::from)?;
                sqlx::query("DELETE FROM ssh_departed WHERE owner=?")
                    .bind(&key)
                    .execute(&mut *tx)
                    .await
                    .map_err(anyhow::Error::from)?;
                sqlx::query("UPDATE ssh_relocations SET phase='installed' WHERE transfer=?")
                    .bind(&id)
                    .execute(&mut *tx)
                    .await
                    .map_err(anyhow::Error::from)?;
                tx.commit().await.map_err(anyhow::Error::from)?;
            }
            json!(true)
        }
        ("retire", "sending") => {
            let mut tx = db.begin().await.map_err(anyhow::Error::from)?;
            let old: Option<i64> =
                sqlx::query_scalar("SELECT machine_id FROM ssh_accounts WHERE fingerprint=?")
                    .bind(&key)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(anyhow::Error::from)?
                    .flatten();
            sqlx::query("DELETE FROM ssh_accounts WHERE fingerprint=?")
                .bind(&key)
                .execute(&mut *tx)
                .await
                .map_err(anyhow::Error::from)?;
            if let Some(n) = old {
                sqlx::query("DELETE FROM machines WHERE id=?")
                    .bind(n)
                    .execute(&mut *tx)
                    .await
                    .map_err(anyhow::Error::from)?;
            }
            sqlx::query("INSERT OR IGNORE INTO ssh_departed VALUES(?)")
                .bind(&key)
                .execute(&mut *tx)
                .await
                .map_err(anyhow::Error::from)?;
            sqlx::query("UPDATE ssh_relocations SET phase='retired' WHERE transfer=?")
                .bind(&id)
                .execute(&mut *tx)
                .await
                .map_err(anyhow::Error::from)?;
            tx.commit().await.map_err(anyhow::Error::from)?;
            if let Some(n) = old {
                store.machines.remove(&n);
            }
            json!(true)
        }
        ("cancel", "sending" | "cancelled") => {
            sqlx::query("UPDATE ssh_relocations SET phase='cancelled' WHERE transfer=?")
                .bind(&id)
                .execute(&db)
                .await
                .map_err(anyhow::Error::from)?;
            json!(true)
        }
        ("install", "installed") | ("retire", "retired") => json!(true),
        _ => return Err(Error::conflict("transfer is in a different phase")),
    };
    Ok(Json(result))
}
