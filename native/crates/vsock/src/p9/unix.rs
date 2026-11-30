// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use super::*;
use cap_std::fs::{DirBuilder, DirBuilderExt};

const DIR: u32 = 1 << 31;
const SYMLINK: u32 = 1 << 25;

// NetBSD's mount_9p uses the numeric Rerror field directly as a guest errno.
pub(super) fn netbsd_errno(error: &Error) -> u32 {
    match error.kind() {
        ErrorKind::NotFound => 2,
        ErrorKind::PermissionDenied => 13,
        ErrorKind::AlreadyExists => 17,
        ErrorKind::NotADirectory => 20,
        ErrorKind::IsADirectory => 21,
        ErrorKind::InvalidInput | ErrorKind::InvalidData => 22,
        ErrorKind::ReadOnlyFilesystem => 30,
        ErrorKind::DirectoryNotEmpty => 66,
        ErrorKind::Unsupported => 45,
        _ => 5,
    }
}

fn stat(export: &Export, path: &std::path::Path, m: &Metadata) -> io::Result<Vec<u8>> {
    let mut out = vec![0; 8]; // size, type, dev
    qid(&mut out, m);
    let kind = if m.is_dir() {
        DIR
    } else if m.is_symlink() {
        SYMLINK
    } else {
        0
    };
    out.extend((kind | m.mode() & 0o777).to_le_bytes());
    out.extend((m.atime() as u32).to_le_bytes());
    out.extend((m.mtime() as u32).to_le_bytes());
    out.extend(m.len().to_le_bytes());
    string(&mut out, path.file_name().map_or(b"/", |n| n.as_bytes()))?;
    string(&mut out, m.uid().to_string().as_bytes())?;
    string(&mut out, m.gid().to_string().as_bytes())?;
    string(&mut out, b"")?;
    if m.is_symlink() {
        string(
            &mut out,
            export.root.read_link_contents(path)?.as_os_str().as_bytes(),
        )?;
    } else {
        string(&mut out, b"")?;
    }
    out.extend(m.uid().to_le_bytes());
    out.extend(m.gid().to_le_bytes());
    out.extend(u32::MAX.to_le_bytes());
    let size = u16::try_from(out.len() - 2).map_err(|_| ErrorKind::InvalidData)?;
    out[..2].copy_from_slice(&size.to_le_bytes());
    Ok(out)
}

impl Server {
    pub(super) fn unix_readdir(
        &self,
        id: u32,
        offset: u64,
        count: usize,
        out: &mut Vec<u8>,
    ) -> io::Result<()> {
        let (f, e, _) = self.lookup(id)?;
        let mut cursor = 0;
        out.extend([0; 4]);
        for entry in e.root.read_dir(&f.path)? {
            let path = f.path.join(entry?.file_name());
            let item = stat(e, &path, &e.root.symlink_metadata(&path)?)?;
            if cursor >= offset {
                if out.len() - 11 + item.len() > count.min(self.msize - 11) {
                    break;
                }
                out.extend(&item);
            }
            cursor += item.len() as u64;
        }
        let size = (out.len() - 11) as u32;
        out[7..11].copy_from_slice(&size.to_le_bytes());
        Ok(())
    }

    pub(super) fn unix_request(
        &mut self,
        op: u8,
        mut r: Fields<'_>,
        out: &mut Vec<u8>,
    ) -> io::Result<()> {
        let id = r.word()?;
        let (f, e, m) = self.lookup(id)?;
        match op {
            T_OPEN | T_CREATE => {
                let (name, perm) = if op == T_CREATE {
                    e.writable()?;
                    (Some(r.name()?), r.word()?)
                } else {
                    (None, 0)
                };
                let mode = r.take(1)?[0];
                if name.is_some() && !r.string()?.is_empty()
                    || perm & !(DIR | 0o777) != 0
                    || mode & !0x13 != 0
                {
                    return Err(ErrorKind::Unsupported.into());
                }
                if let Some(name) = name
                    && perm & DIR != 0
                {
                    if mode != 0 {
                        return Err(ErrorKind::InvalidInput.into());
                    }
                    let path = f.path.join(name);
                    let mut builder = DirBuilder::new();
                    builder.mode(perm & 0o777);
                    e.root.create_dir_with(&path, &builder)?;
                    let file = e.root.open(&path)?;
                    let meta = file.metadata()?;
                    let mut fid = Fid::new(f.export, path, &meta);
                    fid.file = Some(file.into_std());
                    self.fids.insert(id, fid);
                    qid(out, &meta);
                    out.extend(0u32.to_le_bytes());
                } else {
                    let access = mode & 3;
                    let mut flags = if access == 3 { 0 } else { u32::from(access) }; // OEXEC reads
                    if mode & 0x10 != 0 {
                        flags |= 512;
                    }
                    self.open_fid(id, name, flags, perm & 0o777, out)?;
                }
            }
            T_REMOVE => {
                let export = f.export;
                let path = f.path.clone();
                self.fids.remove(&id); // Tremove clunks even when removal fails
                let e = &self.exports[export];
                e.writable()?;
                if path == std::path::Path::new(".") {
                    return Err(ErrorKind::PermissionDenied.into());
                }
                if m.is_dir() {
                    e.root.remove_dir(path)?;
                } else {
                    e.root.remove_file(path)?;
                }
            }
            T_STAT => {
                let record = stat(e, &f.path, &m)?;
                out.extend(
                    u16::try_from(record.len())
                        .map_err(|_| ErrorKind::InvalidData)?
                        .to_le_bytes(),
                );
                out.extend(record);
            }
            T_WSTAT => {
                e.writable()?;
                let len = r.short()? as usize;
                let mut record = Fields(r.take(len)?);
                let len = record.short()? as usize;
                let mut fields = Fields(record.take(len)?);
                fields.take(19)?; // type, dev, qid
                let mode = fields.word()?;
                let atime = fields.word()?;
                let mtime = fields.word()?;
                let size = fields.long()?;
                let name = fields.string()?;
                let uid = fields.string()?;
                let gid = fields.string()?;
                let muid = fields.string()?;
                let extension = fields.string()?;
                let ids = [fields.word()?, fields.word()?, fields.word()?];
                if !uid.is_empty()
                    || !gid.is_empty()
                    || !muid.is_empty()
                    || !extension.is_empty()
                    || ids != [u32::MAX; 3]
                {
                    return Err(ErrorKind::Unsupported.into());
                }
                let rename = if name.is_empty() {
                    None
                } else {
                    if name == "."
                        || name == ".."
                        || name.contains(['/', '\0'])
                        || f.path == std::path::Path::new(".")
                    {
                        return Err(ErrorKind::InvalidInput.into());
                    }
                    Some((f.export, f.path.clone(), f.path.with_file_name(name)))
                };
                let mut mask = 0u32;
                if mode != u32::MAX {
                    mask |= 1;
                }
                if size != u64::MAX {
                    mask |= 8;
                }
                if atime != u32::MAX {
                    mask |= 16 | 128;
                }
                if mtime != u32::MAX {
                    mask |= 32 | 256;
                }
                if mask != 0 {
                    let mut args = Vec::new();
                    for v in [id, mask, mode, 0, 0] {
                        args.extend(v.to_le_bytes());
                    }
                    for v in [size, u64::from(atime), 0, u64::from(mtime), 0] {
                        args.extend(v.to_le_bytes());
                    }
                    self.handle(T_SETATTR, Fields(&args), out)?;
                }
                if let Some((export, from, to)) = rename {
                    self.rename(export, from, to)?;
                }
            }
            _ => unreachable!(),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cap_std::{ambient_authority, fs::Dir};

    #[test]
    fn empty_attach_selects_only_the_export_bound_to_the_port() {
        let temp = tempfile::tempdir().unwrap();
        let exports = [false, true]
            .into_iter()
            .enumerate()
            .map(|(i, ro)| Export {
                name: format!("fs{i}"),
                guest: format!("/mnt/{i}"),
                root: Dir::open_ambient_dir(temp.path(), ambient_authority()).unwrap(),
                ro,
            })
            .collect();
        let mut server = Server::new(Arc::new(exports), Some(1));
        let mut req = Vec::from(8192u32.to_le_bytes());
        string(&mut req, b"9P2000.u").unwrap();
        server
            .handle(T_VERSION, Fields(&req), &mut vec![0; 7])
            .unwrap();
        assert!(server.unix);

        let mut attach = Vec::from(1u32.to_le_bytes());
        attach.extend(u32::MAX.to_le_bytes());
        string(&mut attach, b"root").unwrap();
        let mut other = attach.clone();
        string(&mut other, b"fs0").unwrap();
        assert!(
            server
                .handle(T_ATTACH, Fields(&other), &mut vec![0; 7])
                .is_err()
        );
        string(&mut attach, b"").unwrap();
        attach.extend(u32::MAX.to_le_bytes());
        server
            .handle(T_ATTACH, Fields(&attach), &mut vec![0; 7])
            .unwrap();

        let mut create = Vec::from(1u32.to_le_bytes());
        string(&mut create, b"denied").unwrap();
        create.extend(0o644u32.to_le_bytes());
        create.push(1);
        string(&mut create, b"").unwrap();
        let err = server
            .handle(T_CREATE, Fields(&create), &mut vec![0; 7])
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::ReadOnlyFilesystem);
        assert!(!temp.path().join("denied").exists());
    }
}
