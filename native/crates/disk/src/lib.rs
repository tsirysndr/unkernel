// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

mod http;
pub use http::{download, is_url};
mod template;
pub use template::open_data;

use std::os::unix::fs::FileExt;
use std::{collections::HashMap, fs::File, io};

pub fn is_remote_disk(path: &std::path::Path) -> bool {
    path.to_str().is_some_and(|s| s.starts_with("ukdisk://"))
}

enum Backing {
    Remote(unkernel_remote_disk::Client),
    File(File),
    Http(http::Remote),
}
impl Backing {
    fn read_exact_at(&self, buf: &mut [u8], off: u64) -> io::Result<()> {
        match self {
            Self::File(f) => f.read_exact_at(buf, off),
            Self::Remote(r) => r.read(off, buf),
            Self::Http(r) => r.read(buf, off),
        }
    }
}
pub struct Disk {
    file: Backing,
    size: u64,
    readonly: bool,
    overlay: Option<HashMap<u64, Box<[u8; 4096]>>>,
}

impl Disk {
    pub fn open(
        path: impl AsRef<std::path::Path>,
        readonly: bool,
        snapshot: bool,
    ) -> io::Result<Self> {
        let path = path.as_ref();
        if let Some(authority) = path.to_str().and_then(|s| s.strip_prefix("ukdisk://")) {
            let remote = unkernel_remote_disk::Client::connect(authority, !readonly && !snapshot)?;
            return Ok(Self {
                size: remote.size(),
                file: Backing::Remote(remote),
                readonly,
                overlay: (snapshot && !readonly).then(Default::default),
            });
        }
        if is_url(path) {
            let remote = http::Remote::open(path.to_str().unwrap())?;
            return Ok(Self {
                size: remote.size,
                file: Backing::Http(remote),
                readonly,
                overlay: (!readonly).then(Default::default),
            });
        }
        let file = File::options()
            .read(true)
            .write(!readonly && !snapshot)
            .open(path)?;
        Self::from_file(file, readonly, snapshot)
    }

    fn from_file(file: File, readonly: bool, snapshot: bool) -> io::Result<Self> {
        let meta = file.metadata()?;
        if !meta.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "disk must be a raw image file",
            ));
        }
        Ok(Self {
            file: Backing::File(file),
            size: meta.len(),
            readonly,
            overlay: (snapshot && !readonly).then(Default::default),
        })
    }

    pub fn size(&self) -> u64 {
        self.size
    }
    pub fn readonly(&self) -> bool {
        self.readonly
    }
    pub fn flush(&self) -> io::Result<()> {
        if self.overlay.is_some() || self.readonly {
            Ok(())
        } else {
            match &self.file {
                Backing::File(f) => f.sync_data(),
                Backing::Remote(r) => r.flush(),
                Backing::Http(_) => Ok(()),
            }
        }
    }

    pub fn read(&self, buf: &mut [u8], off: u64) -> io::Result<()> {
        if off
            .checked_add(buf.len() as u64)
            .is_none_or(|end| end > self.size)
        {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        if self.overlay.as_ref().is_none_or(|pages| pages.is_empty()) {
            return self.file.read_exact_at(buf, off);
        }
        if let Some(pages) = &self.overlay {
            let mut done = 0;
            while done < buf.len() {
                let at = off + done as u64;
                let start = (at % 4096) as usize;
                let n = (4096 - start).min(buf.len() - done);
                if let Some(page) = pages.get(&(at / 4096)) {
                    buf[done..done + n].copy_from_slice(&page[start..start + n]);
                } else {
                    self.file.read_exact_at(&mut buf[done..done + n], at)?;
                }
                done += n;
            }
        }
        Ok(())
    }

    pub fn write(&mut self, buf: &[u8], off: u64) -> io::Result<()> {
        if self.readonly {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        if off
            .checked_add(buf.len() as u64)
            .is_none_or(|end| end > self.size)
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let Some(pages) = &mut self.overlay else {
            return match &self.file {
                Backing::File(f) => f.write_all_at(buf, off),
                Backing::Remote(r) => r.write(off, buf),
                Backing::Http(_) => Err(io::ErrorKind::PermissionDenied.into()),
            };
        };
        let mut done = 0;
        while done < buf.len() {
            let at = off + done as u64;
            let base = at / 4096 * 4096;
            let start = (at - base) as usize;
            let n = (4096 - start).min(buf.len() - done);
            let page = match pages.entry(at / 4096) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    let mut page = Box::new([0; 4096]);
                    let valid = (self.size - base).min(4096) as usize;
                    if n != valid {
                        self.file.read_exact_at(&mut page[..valid], base)?;
                    }
                    e.insert(page)
                }
            };
            page[start..start + n].copy_from_slice(&buf[done..done + n]);
            done += n;
        }
        Ok(())
    }
}

impl Disk {
    fn checkpoint_id(&self, copy: Option<&File>) -> io::Result<[u8; 32]> {
        use sha2::{Digest, Sha256};
        let Backing::File(f) = &self.file else {
            return Err(io::Error::other("checkpoint requires local disk images"));
        };
        let mut hash = Sha256::new();
        hash.update(self.size.to_le_bytes());
        hash.update([self.readonly as u8]);
        let mut buf = vec![0; 1024 * 1024];
        let mut at = 0;
        while at < self.size {
            let n = (self.size - at).min(buf.len() as u64) as usize;
            f.read_exact_at(&mut buf[..n], at)?;
            if let Some(copy) = copy
                && buf[..n].iter().any(|byte| *byte != 0)
            {
                copy.write_all_at(&buf[..n], at)?;
            }
            hash.update(&buf[..n]);
            at += n as u64;
        }
        Ok(hash.finalize().into())
    }
    pub fn save_overlay(
        &self,
        out: &mut impl io::Write,
        checkpoint: &std::path::Path,
    ) -> io::Result<()> {
        // Managed SSH guests have one writable private disk. Copy it while
        // the CPUs are parked, in the same pass that fingerprints its bytes.
        let disk_path = checkpoint.with_extension("disk");
        let mut copy = None;
        if self.overlay.is_none() && !self.readonly {
            let file = tempfile::NamedTempFile::new_in(disk_path.parent().unwrap())?;
            file.as_file().set_len(self.size)?;
            copy = Some(file);
        }
        out.write_all(&self.checkpoint_id(copy.as_ref().map(|f| f.as_file()))?)?;
        if let Some(file) = copy {
            file.as_file().sync_all()?;
            file.persist_noclobber(disk_path)?;
        }
        let n = self.overlay.as_ref().map_or(0, HashMap::len) as u64;
        out.write_all(&n.to_le_bytes())?;
        if let Some(pages) = &self.overlay {
            for (index, page) in pages {
                out.write_all(&index.to_le_bytes())?;
                out.write_all(&page[..])?;
            }
        }
        Ok(())
    }
    pub fn restore_overlay(&mut self, input: &mut impl io::Read) -> io::Result<()> {
        let mut id = [0; 32];
        input.read_exact(&mut id)?;
        if self.checkpoint_id(None)? != id {
            return Err(io::Error::other(
                "checkpoint disk contents or access mode differ",
            ));
        }
        let mut word = [0; 8];
        input.read_exact(&mut word)?;
        let count = u64::from_le_bytes(word);
        if count == 0 {
            return Ok(());
        }
        if count > self.size.div_ceil(4096) {
            return Err(io::Error::other("invalid checkpoint disk page count"));
        }
        let pages = self
            .overlay
            .as_mut()
            .ok_or_else(|| io::Error::other("dirty pages on read-only disk"))?;
        for _ in 0..count {
            input.read_exact(&mut word)?;
            let index = u64::from_le_bytes(word);
            if index >= self.size.div_ceil(4096) || pages.contains_key(&index) {
                return Err(io::Error::other("invalid checkpoint disk page"));
            }
            let mut page = Box::new([0; 4096]);
            input.read_exact(&mut page[..])?;
            pages.insert(index, page);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_preserves_backing_across_partial_pages() {
        let image = tempfile::NamedTempFile::new().unwrap();
        let original = vec![17; 4200];
        image.as_file().write_all_at(&original, 0).unwrap();
        let mut disk = Disk::open(image.path(), false, true).unwrap();
        disk.write(&[42; 16], 4090).unwrap();
        disk.write(&[7], 4096).unwrap();
        disk.flush().unwrap();
        let mut actual = vec![0; 4200];
        disk.read(&mut actual, 0).unwrap();
        let mut expected = original.clone();
        expected[4090..4106].fill(42);
        expected[4096] = 7;
        assert_eq!(actual, expected);
        assert!(disk.write(&[1; 2], 4199).is_err());
        assert_eq!(std::fs::read(image.path()).unwrap(), original);
    }
}
