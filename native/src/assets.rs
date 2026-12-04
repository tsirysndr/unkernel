// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

fn cache() -> Result<PathBuf> {
    if let Some(p) = env::var_os("UNKERNEL_CACHE_DIR") {
        return Ok(p.into());
    }
    let home = env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .context("set UNKERNEL_CACHE_DIR to cache release images")?;
    Ok(home.join("unkernel"))
}

pub fn release(name: &str) -> Result<String> {
    let base = match env::var("UNKERNEL_RELEASE_URL") {
        Ok(url) => url,
        Err(_) => {
            let package: serde_json::Value =
                serde_json::from_str(include_str!("../../package.json"))?;
            let version = package["version"]
                .as_str()
                .context("missing package version")?;
            format!("https://github.com/pithings/unkernel/releases/download/v{version}")
        }
    };
    Ok(format!("{}/{name}", base.trim_end_matches('/')))
}

// Publish complete files atomically. Writable guest disks can have another
// session using them: never replace a file that won a concurrent download.
fn cached(url: &str, dest: &Path, unpack: bool, check: Option<(u64, &str)>) -> Result<PathBuf> {
    let parent = dest.parent().context("missing cache directory")?;
    fs::create_dir_all(parent)?;
    if !dest.is_file() {
        eprintln!("Downloading {url}");
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        if unpack {
            let mut decoder = flate2::write::GzDecoder::new(temp.as_file_mut());
            unkernel_disk::download(url, &mut decoder)?;
            decoder.finish()?;
        } else {
            unkernel_disk::download(url, temp.as_file_mut())?;
        }
        if let Some((size, hash)) = check {
            verify(temp.path(), size, hash)?;
        }
        match temp.persist_noclobber(dest) {
            Ok(_) => return Ok(dest.into()),
            Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    if let Some((size, hash)) = check {
        verify(dest, size, hash)?;
    }
    Ok(dest.into())
}

fn verify(path: &Path, size: u64, hash: &str) -> Result<()> {
    let mut file = fs::File::open(path)?;
    let mut digest = Sha256::new();
    ensure!(
        file.metadata()?.len() == size,
        "wrong size for {}",
        path.display()
    );
    io::copy(&mut file, &mut digest)?;
    ensure!(
        format!("{:x}", digest.finalize()) == hash,
        "checksum mismatch for {}",
        path.display()
    );
    Ok(())
}

pub fn local(path: PathBuf) -> Result<PathBuf> {
    if !unkernel_disk::is_url(&path) {
        return Ok(path);
    }
    let url = path.to_str().unwrap();
    let key = format!("{:x}", Sha256::digest(url.as_bytes()));
    let dest = cache()?.join("native").join(key);
    cached(url, &dest, false, None)
}

pub fn zircon(name: &str) -> Result<PathBuf> {
    let base = env::var("UNKERNEL_RELEASE_URL").unwrap_or_else(|_| {
        "https://github.com/tsirysndr/unkernel-assets/releases/download/zircon-40ce2695345e".into()
    });
    local(format!("{}/{name}", base.trim_end_matches('/')).into())
}

pub fn image(os: &str) -> Result<PathBuf> {
    let url = release(&format!("{os}.img.gz"))?;
    let key = format!("{:x}", Sha256::digest(url.as_bytes()));
    cached(
        &url,
        &cache()?.join("native").join(key).join(format!("{os}.img")),
        true,
        None,
    )
}

pub fn distro(name: &str) -> Result<PathBuf> {
    let index = local(PathBuf::from(release("distros.json")?))?;
    let doc: serde_json::Value = serde_json::from_reader(fs::File::open(index)?)?;
    let entry = doc["distros"]
        .as_array()
        .context("invalid distros.json")?
        .iter()
        .find(|e| e["name"] == name)
        .context("distro absent from release index")?;
    let file = entry["file"].as_str().context("missing distro filename")?;
    ensure!(
        [format!("{name}.erofs"), format!("{name}.ext4")]
            .iter()
            .any(|v| v == file),
        "invalid distro filename"
    );
    let hash = entry["sha256"].as_str().context("missing distro sha256")?;
    ensure!(
        hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid distro sha256"
    );
    let size = entry["size"].as_u64().context("missing distro size")?;
    cached(
        &release(file)?,
        &cache()?.join("native").join(hash).join(file),
        false,
        Some((size, hash)),
    )
}
