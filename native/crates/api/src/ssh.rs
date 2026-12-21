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
    #[serde(default)]
    template: PathBuf,
}

pub async fn migrate(
    db: &SqlitePool,
    locks: &std::path::Path,
    xnu_base: &std::path::Path,
) -> Result<()> {
    sqlx::query("CREATE TABLE IF NOT EXISTS ssh_accounts(
        fingerprint TEXT PRIMARY KEY, machine_id INTEGER UNIQUE REFERENCES machines(id) ON DELETE SET NULL,
        guest TEXT NOT NULL, disk_bytes INTEGER NOT NULL, daily_seconds INTEGER NOT NULL, day INTEGER NOT NULL DEFAULT 0,
        used INTEGER NOT NULL DEFAULT 0)").execute(db).await?;
    sqlx::raw_sql("CREATE TABLE IF NOT EXISTS ssh_node (singleton INTEGER PRIMARY KEY CHECK(singleton=1), id TEXT NOT NULL);
        INSERT OR IGNORE INTO ssh_node VALUES(1, lower(hex(randomblob(16))));").execute(db).await?;
    // Use a new filename for guests transitioning from per-boot storage.
    // A private image left from a previous configuration may contain older data.
    let mut tx = db.begin().await?;
    let rows = sqlx::query_as::<_, (String, Option<i64>, Option<String>)>(
        "SELECT fingerprint,machine_id,spec FROM ssh_accounts LEFT JOIN machines ON machine_id=machines.id WHERE guest='xnu' AND disk_bytes=0",
    ).fetch_all(&mut *tx).await?;
    for (key, id, json) in rows {
        if let (Some(id), Some(json)) = (id, json) {
            let mut spec: Spec = serde_json::from_str(&json)?;
            spec.args.push("--persist-disks".into());
            spec.args.push(format!(
                "--private-root-copy={}",
                private_disk(locks, &key, "xnu").display()
            ));
            sqlx::query("UPDATE machines SET spec=? WHERE id=?")
                .bind(serde_json::to_string(&spec)?)
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        let bytes = i64::try_from(
            fs::metadata(xnu_base)
                .context("read XNU base for private disk reservation")?
                .len(),
        )?;
        ensure!(bytes > 0, "empty XNU base image");
        sqlx::query("UPDATE ssh_accounts SET disk_bytes=? WHERE fingerprint=?")
            .bind(bytes)
            .bind(key)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub(super) fn private_disk(locks: &std::path::Path, key: &str, guest: &str) -> PathBuf {
    if guest == "xnu" {
        locks.join(format!("ssh-{key}-xnu.img"))
    } else {
        locks.join(format!("ssh-{key}.img"))
    }
}

pub(super) async fn node_id(store: &Store) -> Result<String, Error> {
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
        serde_json::json!({"id":node_id(&store).await?, "keys":keys,"relocation":u8::from(!store.bsdkrun)}),
    ))
}

pub(crate) async fn admission(
    State(app): State<App>,
    Json(q): Json<Quota>,
) -> Result<Json<String>, Error> {
    let store = app.lock().await;
    store.available()?;
    let cpus = store.ssh_guest_cpus.unwrap_or(q.cpus);
    let bytes = if store.bsdkrun {
        super::bsdkrun::reservation(&q.guest, q.network, cpus)?
    } else {
        q.disk()?.1
    };
    capacity(
        &store,
        cpus,
        q.memory_mib,
        bytes,
    )
    .await?;
    Ok(Json(node_id(&store).await?))
}

impl Quota {
    fn disk(&self) -> Result<(PathBuf, u64), Error> {
        super::check_guest_enabled(&self.guest).map_err(Error::bad)?;
        match self.guest.as_str() {
            guest if crate::LINUX_DISTROS.contains(&guest) => {
                let template = self
                    .template
                    .canonicalize()
                    .context("resolve SSH data disk template")?;
                let size = disk_size(&template)?;
                Ok((template, size))
            }
            "zircon" => {
                let zbi = PathBuf::from("vendor/build/zircon/debian.zbi");
                let bytes = fs::metadata(&zbi).context("read Zircon boot image")?.len();
                Ok((zbi, bytes))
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
    let (remaining, state, row, disk_bytes): (i64, Option<String>, Option<i64>, i64) = sqlx::query_as(
        "SELECT daily_seconds - CASE WHEN day=unixepoch()/86400 THEN used ELSE 0 END, state, machine_id, disk_bytes
         FROM ssh_accounts LEFT JOIN machines ON id=machine_id WHERE fingerprint=?",
    )
    .bind(&key)
    .fetch_optional(&store.db)
    .await
    .map_err(anyhow::Error::from)?
    .ok_or_else(Error::missing)?;
    let machine = row.and_then(|id| store.machines.get(&id));
    let profile = machine.and_then(|m| m.status.metadata.as_ref());
    Ok(Json(serde_json::json!({
        "mounted_disks": machine.and_then(|m| m.live.as_ref()).and_then(|live| {
            let path = live.sockets.path();
            if !store.bsdkrun || !path.join("bsdkrun-agent").is_file() { return None; }
            let bytes = std::fs::read(path.join("bsdkrun-mounted")).ok()?;
            serde_json::from_slice::<Vec<String>>(&bytes).ok()
        }),
        "disk_node": if store.bsdkrun && super::volumes::enabled() {Some(node_id(&store).await?)}else{None},
        "can_branch": machine.is_some_and(|m| if store.bsdkrun {
            m.live.is_none() && super::bsdkrun::has_branch_disks(&store.locks.join("bsdkrun"), &key)
        } else {
            matches!(m.branch_source(), Some(super::store::BranchSource::Live(_)))
        }),
        "parent_id": machine.and_then(|m| m.status.parent_id.as_deref()),
        "name": machine.map(|m| &m.status.name),
        "network": machine.and_then(|m| m.live.as_ref()).and_then(|live| {
            let bytes = std::fs::read(live.sockets.path().join("network.json")).ok()?;
            serde_json::from_slice::<serde_json::Value>(&bytes).ok()
        }),
        "remaining_seconds": remaining,
        "state": state,
        "id": machine.map(|m| &m.status.id),
        "cpus": profile.map(|p| p.cpus),
        "memory_mib": profile.and_then(|p| p.memory_mib),
        "disk_bytes": disk_bytes,
    })))
}

// Keep the captured RAM and the matching private disk from the same park point.
// The worker owns all paths; callers can supply only account and instance IDs.
pub(crate) async fn branch(
    State(app): State<App>,
    Path((owner, instance, child)): Path<(String, String, String)>,
) -> Result<(StatusCode, Json<Status>), Error> {
    if [&owner, &instance, &child]
        .iter()
        .any(|key| key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()))
        || owner == child
    {
        return Err(Error::bad("invalid branch identifier"));
    }
    if app.lock().await.bsdkrun {
        return branch_vm(app, owner, instance, child).await;
    }
    let (id, guest, size, daily, mut spec, meta, socket, dir, target) = {
        let store = app.lock().await;
        store.available()?;
        crate::relocation::available(&store.db, &owner).await?;
        let (id, guest, size, daily): (i64, String, u64, u32) =
            sqlx::query_as::<_, (i64, String, i64, u32)>("SELECT machine_id,guest,disk_bytes,daily_seconds FROM ssh_accounts WHERE fingerprint=? AND machine_id IS NOT NULL AND (day!=unixepoch()/86400 OR used<daily_seconds)")
            .bind(&owner).fetch_optional(&store.db).await.map_err(anyhow::Error::from)?
            .map(|(id, guest, size, daily)| (id, guest, size as u64, daily)).ok_or_else(Error::missing)?;
        let m = store
            .machines
            .get(&id)
            .filter(|m| m.status.id == instance)
            .ok_or_else(Error::missing)?;
        let Some(super::store::BranchSource::Live(socket)) = m.branch_source() else {
            return Err(Error::conflict("sandbox is not ready to branch"));
        };
        let meta = m
            .status
            .metadata
            .clone()
            .context("missing machine profile")?;
        capacity(
            &store,
            meta.cpus,
            meta.memory_mib.context("missing memory size")?,
            size,
        )
        .await?;
        let dir = tempfile::Builder::new()
            .prefix("branch-")
            .tempdir_in(&store.locks)
            .map_err(anyhow::Error::from)?;
        (
            id,
            guest.clone(),
            size,
            daily,
            m.spec.clone(),
            meta,
            socket,
            dir,
            private_disk(&store.locks, &child, &guest),
        )
    };
    let file = dir.path().join("state.kw");
    tokio::time::timeout(
        std::time::Duration::from_secs(180),
        unkernel_client::branch::capture(&socket, &file),
    )
    .await
    .map_err(|_| Error::conflict("checkpoint timed out"))?
    .map_err(|e| Error::conflict(format!("{e:#}")))?;
    let mut store = app.lock().await;
    store.available()?;
    crate::relocation::available(&store.db, &owner).await?;
    let m = store
        .machines
        .get(&id)
        .filter(|m| m.status.id == instance)
        .ok_or_else(Error::missing)?;
    if !matches!(m.branch_source(), Some(super::store::BranchSource::Live(current)) if current == socket)
    {
        return Err(Error::conflict("source sandbox restarted during capture"));
    }
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM ssh_accounts WHERE fingerprint=?)")
            .bind(&child)
            .fetch_one(&store.db)
            .await
            .map_err(anyhow::Error::from)?;
    if exists {
        return Err(Error::conflict("branch already exists"));
    }
    let disk = file.with_extension("disk");
    if fs::metadata(&disk).context("read captured disk")?.len() != size {
        return Err(Error::conflict(
            "captured disk size differs from reservation",
        ));
    }
    capacity(
        &store,
        meta.cpus,
        meta.memory_mib.context("missing memory size")?,
        size.saturating_sub(fs::metadata(&disk).context("read captured disk")?.blocks() * 512),
    )
    .await?;
    let opt = if crate::LINUX_DISTROS.contains(&guest.as_str()) {
        "--data="
    } else {
        "--private-root-copy="
    };
    let arg = spec
        .args
        .iter_mut()
        .find(|arg| arg.starts_with(opt))
        .context("missing private disk")?;
    *arg = format!("{opt}{}", target.display());
    fs::hard_link(&disk, &target).context("publish branch disk")?;
    let result = store
        .create(
            spec,
            Some((
                instance,
                id,
                file.to_str().context("invalid checkpoint path")?,
            )),
            Some((&child, &guest, size, daily)),
        )
        .await;
    match result {
        Ok(status) => {
            let _ = dir.keep();
            let _ = fs::remove_file(disk);
            Ok((StatusCode::CREATED, Json(status)))
        }
        Err(err) => {
            let _ = fs::remove_file(target);
            Err(err)
        }
    }
}

async fn branch_vm(
    app: App,
    owner: String,
    instance: String,
    child: String,
) -> Result<(StatusCode, Json<Status>), Error> {
    let (id, guest, size, daily, meta, state, _source_lock) = {
        let store = app.lock().await;
        store.available()?;
        let (id, guest, size, daily) =
            sqlx::query_as::<_, (i64, String, i64, u32)>(
                "SELECT machine_id,guest,disk_bytes,daily_seconds FROM ssh_accounts
                 WHERE fingerprint=? AND machine_id IS NOT NULL AND (day!=unixepoch()/86400 OR used<daily_seconds)",
            )
            .bind(&owner)
            .fetch_optional(&store.db)
            .await
            .map_err(anyhow::Error::from)?
            .ok_or_else(Error::missing)?;
        let m = store.machines.get(&id).filter(|m| m.status.id == instance)
            .ok_or_else(Error::missing)?;
        let state = store.locks.join("bsdkrun");
        if m.live.is_some() || !crate::bsdkrun::has_branch_disks(&state, &owner) {
            return Err(Error::conflict("stop the VM before branching its disks"));
        }
        capacity(&store, 0, 0, size as u64).await?;
        let lock = fs::OpenOptions::new().create(true).truncate(false).write(true)
            .open(store.locks.join(id.to_string())).map_err(anyhow::Error::from)?;
        lock.try_lock().map_err(|_| Error::conflict("sandbox disk is busy"))?;
        let meta = m.status.metadata.clone().context("missing machine profile")?;
        (id, guest, size as u64, daily, meta, state, lock)
    };

    crate::bsdkrun::copy_branch_disks(&state, &owner, &child).await?;
    let result = async {
        let mut store = app.lock().await;
        let m = store.machines.get(&id).filter(|m| m.status.id == instance)
            .ok_or_else(Error::missing)?;
        if m.live.is_some() {
            return Err(Error::conflict("source sandbox started during capture"));
        }
        let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM ssh_accounts WHERE fingerprint=?)")
            .bind(&child).fetch_one(&store.db).await.map_err(anyhow::Error::from)?;
        if exists {
            return Err(Error::conflict("branch already exists"));
        }
        let spec = crate::bsdkrun::spec(&guest, &child, meta.cpus, meta.memory_mib.context("missing memory size")?);
        // The branch row records lineage. VM disks live under the child's owner
        // key and there is no RAM checkpoint to restore.
        let marker = state.join(format!(".vm-branch-{child}"));
        store.create(spec, Some((instance, id, marker.to_str().context("invalid branch path")?)),
            Some((&child, &guest, size, daily))).await
    }.await;
    if result.is_err() {
        let _ = crate::bsdkrun::remove_branch_disks(&state, &child).await;
    }
    Ok((StatusCode::CREATED, Json(result?)))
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

pub(super) async fn capacity(
    store: &Store,
    cpus: u32,
    memory: u32,
    new_disk: u64,
) -> Result<(), Error> {
    let resources = available_resources(store).await?;
    if !store.ssh_cpu_overcommit && i128::from(cpus) > resources.0 {
        return Err(full("vCPUs"));
    }
    if u64::from(memory) * 1024 * 1024 > resources.1 {
        return Err(full("memory"));
    }
    if i128::from(new_disk) > resources.2 {
        return Err(full("disk space"));
    }
    Ok(())
}

pub(crate) async fn resources(State(app): State<App>) -> Result<Json<serde_json::Value>, Error> {
    let store = app.lock().await;
    let (cores, memory, disk) = available_resources(&store).await?;
    Ok(Json(
        serde_json::json!({"cpus":cores.max(0) as u64,"cpu_overcommit":store.ssh_cpu_overcommit,"memory_bytes":memory,"disk_bytes":disk.max(0) as u64}),
    ))
}
async fn available_resources(store: &Store) -> Result<(i128, u64, i128), Error> {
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
    let (pending_cpu,pending_mem,pending_disk):(i64,i64,i64)=sqlx::query_as("SELECT coalesce(sum(json_extract(manifest,'$.cpus')),0), coalesce(sum(json_extract(manifest,'$.memory')),0), coalesce(sum(json_extract(manifest,'$.reservation')),0) FROM ssh_relocations WHERE phase='receiving'").fetch_one(&store.db).await.map_err(anyhow::Error::from)?;
    let reserved_cpu = reserved_cpu + pending_cpu as u64;
    let reserved_mem = reserved_mem + (pending_mem as u64) * 1024 * 1024;
    let cores = std::thread::available_parallelism()
        .map_err(anyhow::Error::from)?
        .get() as u64;

    let mut system = sysinfo::System::new();
    system.refresh_memory();
    let mut available = system.available_memory();
    if let Some(limits) = system.cgroup_limits() {
        available = available.min(limits.free_memory)
    }

    let stat = rustix::fs::statvfs(&store.locks).map_err(anyhow::Error::from)?;
    let mut free = (stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64);
    free = free.saturating_sub(pending_disk as u64);
    let mut disk = i128::from(free);
    for (key, size, guest, imported) in sqlx::query_as::<_, (String, i64, String, Option<String>)>(
        "SELECT a.fingerprint,a.disk_bytes,a.guest,(SELECT path FROM ssh_relocations r WHERE r.owner=a.fingerprint AND r.phase='installed' AND r.manifest!='null' ORDER BY rowid DESC LIMIT 1) FROM ssh_accounts a",
    )
    .fetch_all(&store.db)
    .await
    .map_err(anyhow::Error::from)?
    {
        // bsdkrun reserves room to create a private root and sparse data disk.
        // Once installed, their occupied blocks are already included in free
        // space, so keep the estimate only for VMs still awaiting their copy.
        if store.bsdkrun && super::bsdkrun::has_branch_disks(&store.locks.join("bsdkrun"), &key) {
            continue;
        }
        // The OpenBSD VM expands its template into a private sparse FFS image.
        // Count its allocated blocks when deciding whether an attach can reboot it.
        let private_ffs = store.bsdkrun && guest == "openbsd-vm";
        let path = if private_ffs {
            super::bsdkrun::openbsd_root_disk(&store.locks.join("bsdkrun"), &key)
        } else {
            imported.map(PathBuf::from).unwrap_or_else(|| private_disk(&store.locks, &key, &guest))
        };
        let allocated = match fs::metadata(path) {
            // A copied BSD or XNU root may share physical extents with the base.
            // Only credit blocks known to belong exclusively to the data disk.
            Ok(meta) if private_ffs || crate::LINUX_DISTROS.contains(&guest.as_str()) => {
                meta.blocks().saturating_mul(512)
            }
            Ok(_) => 0,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
            Err(e) => return Err(anyhow::Error::from(e).into()),
        };
        let outstanding = (size as u64).saturating_sub(allocated);
        disk -= i128::from(outstanding);
    }
    Ok((
        i128::from(cores) - i128::from(reserved_cpu),
        available.saturating_sub(reserved_mem),
        disk,
    ))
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
    crate::relocation::available(&store.db, &key).await?;
    let account = sqlx::query_as::<_, (Option<i64>, i64, String)>(
        "SELECT machine_id,disk_bytes,guest FROM ssh_accounts WHERE fingerprint=?",
    )
    .bind(&key)
    .fetch_optional(&store.db)
    .await
    .map_err(anyhow::Error::from)?;
    if let Some(expected) = headers.get("x-unkernel-instance") {
        let existing = account.as_ref().and_then(|(id, _, _)| *id).and_then(|id| store.machines.get(&id));
        if !existing.is_some_and(|m| expected.as_bytes() == m.status.id.as_bytes() && m.status.parent_id.is_some()) {
            return Err(Error::missing());
        }
    }
    let id = if let Some((Some(id), _, _)) = account {
        let machine = store.machines.get(&id).ok_or_else(Error::missing)?;
        if let Some(live) = &machine.live {
            if machine.status.state != "running" {
                return Err(Error::conflict("machine is not ready"));
            }
            live.access.touch();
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
    } else if store.bsdkrun {
        let cpus = store.ssh_guest_cpus.unwrap_or(q.cpus);
        let size = super::bsdkrun::reservation(&q.guest, q.network, cpus)?;
        if account.as_ref().is_some_and(|(_, _, guest)| guest != &q.guest) {
            return Err(Error::conflict("guest profile differs from the key's existing disk"));
        }
        capacity(&store, cpus, q.memory_mib, if account.is_some() { 0 } else { size }).await?;
        let spec = super::bsdkrun::spec(&q.guest, &key, cpus, q.memory_mib);
        let status = store.create(spec, None, Some((&key, &q.guest, size, q.daily_seconds))).await?;
        store.resolve(&status.id)?
    } else {
        let imported:Option<String>=sqlx::query_scalar("SELECT path FROM ssh_relocations WHERE owner=? AND phase='installed' AND manifest!='null' ORDER BY rowid DESC LIMIT 1").bind(&key).fetch_optional(&store.db).await.map_err(anyhow::Error::from)?;
        let target = imported
            .map(PathBuf::from)
            .unwrap_or_else(|| private_disk(&store.locks, &key, &q.guest));
        let cpus = store.ssh_guest_cpus.unwrap_or(q.cpus);
        let mut args = vec![
            format!("--cpus={cpus}"),
            format!("--mem={}", q.memory_mib),
            if q.network {
                "--net=user"
            } else {
                "--net=none"
            }
            .into(),
        ];
        let (base, size) = q.disk()?;
        args.push("--persist-disks".into());
        if crate::LINUX_DISTROS.contains(&q.guest.as_str()) {
            args.extend([
                "--os=linux".into(),
                format!("--distro={}", q.guest),
                format!("--data={}", target.display()),
                format!("--data-template={}", base.display()),
            ]);
        } else {
            args.push(format!("--os={}", q.guest));
            args.push(format!("--private-root-copy={}", target.display()));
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
            cpus,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn migrate_ephemeral_xnu_to_private_disk() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let base = dir.path().join("base");
        fs::write(&base, [1; 512])?;
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await?;
        sqlx::query("CREATE TABLE machines(id INTEGER PRIMARY KEY, spec TEXT NOT NULL)")
            .execute(&db)
            .await?;
        migrate(&db, dir.path(), &base).await?;
        for (id, guest) in [(1, "xnu"), (2, "freebsd"), (3, "xnu")] {
            let mut spec = serde_json::json!({"args": [format!("--os={guest}"), "--persist-disks", "--private-root-copy=/existing.img", "--cpus=4"]});
            if id == 1 {
                spec["args"] = serde_json::json!(["--os=xnu", "--cpus=4"]);
            }
            sqlx::query("INSERT INTO machines VALUES(?,?)")
                .bind(id)
                .bind(spec.to_string())
                .execute(&db)
                .await?;
            if id < 3 {
                sqlx::query("INSERT INTO ssh_accounts(fingerprint,machine_id,guest,disk_bytes,daily_seconds) VALUES(?,?,?,?,3600)")
                    .bind(guest).bind(id).bind(guest).bind(if id == 1 {0} else {4096}).execute(&db).await?;
            }
        }
        migrate(&db, dir.path(), &base).await?;
        migrate(&db, dir.path(), &base).await?;
        for (id, json) in sqlx::query_as::<_, (i64, String)>("SELECT id,spec FROM machines")
            .fetch_all(&db)
            .await?
        {
            let spec: Spec = serde_json::from_str(&json)?;
            if id == 1 {
                assert_eq!(
                    spec.args,
                    [
                        "--os=xnu".into(),
                        "--cpus=4".into(),
                        "--persist-disks".into(),
                        format!(
                            "--private-root-copy={}",
                            dir.path().join("ssh-xnu-xnu.img").display()
                        )
                    ]
                );
            } else {
                assert!(
                    spec.args
                        .iter()
                        .any(|arg| arg == "--private-root-copy=/existing.img")
                );
                assert!(spec.args.iter().any(|arg| arg == "--persist-disks"));
            }
        }
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT disk_bytes FROM ssh_accounts ORDER BY machine_id")
                .fetch_all(&db)
                .await?,
            [512, 4096]
        );
        Ok(())
    }
}
