// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

mod template;
pub use template::open_data;

use std::os::unix::fs::FileExt;
use std::{collections::HashMap, fs::File, io};

pub struct Disk {
    file: File,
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
        let file = File::options()
            .read(true)
            .write(!readonly && !snapshot)
            .open(path)?;
        let meta = file.metadata()?;
        if !meta.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "disk must be a raw image file",
            ));
        }
        Ok(Self {
            file,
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
            self.file.sync_data()
        }
    }

    pub fn read(&self, buf: &mut [u8], off: u64) -> io::Result<()> {
        self.file.read_exact_at(buf, off)?;
        if let Some(pages) = &self.overlay {
            let mut done = 0;
            while done < buf.len() {
                let at = off + done as u64;
                let start = (at % 4096) as usize;
                let n = (4096 - start).min(buf.len() - done);
                if let Some(page) = pages.get(&(at / 4096)) {
                    buf[done..done + n].copy_from_slice(&page[start..start + n]);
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
            return self.file.write_all_at(buf, off);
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
