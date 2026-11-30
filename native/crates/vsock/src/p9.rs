// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

mod unix;
use crate::Export;
use cap_std::fs::{
    Metadata, MetadataExt, OpenOptions, OpenOptionsExt, Permissions, PermissionsExt,
};
use std::{
    collections::HashMap,
    fs::File,
    io::{self, Error, ErrorKind},
    os::unix::{ffi::OsStrExt, fs::FileExt},
    path::PathBuf,
    sync::Arc,
};

const MAX: usize = 131072;

const T_STATFS: u8 = 8;
const T_LOPEN: u8 = 12;
const T_LCREATE: u8 = 14;
const T_SYMLINK: u8 = 16;
const T_READLINK: u8 = 22;
const T_GETATTR: u8 = 24;
const T_SETATTR: u8 = 26;
const T_READDIR: u8 = 40;
const T_FSYNC: u8 = 50;
const T_LINK: u8 = 70;
const T_MKDIR: u8 = 72;
const T_RENAMEAT: u8 = 74;
const T_UNLINKAT: u8 = 76;
const T_VERSION: u8 = 100;
const T_ATTACH: u8 = 104;
const T_FLUSH: u8 = 108;
const T_WALK: u8 = 110;
const T_OPEN: u8 = 112;
const T_CREATE: u8 = 114;
const T_REMOVE: u8 = 122;
const T_STAT: u8 = 124;
const T_WSTAT: u8 = 126;
const T_READ: u8 = 116;
const T_WRITE: u8 = 118;
const T_CLUNK: u8 = 120;

struct Fields<'a>(&'a [u8]);
impl<'a> Fields<'a> {
    fn take(&mut self, n: usize) -> io::Result<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n).ok_or(ErrorKind::UnexpectedEof)?;
        self.0 = b;
        Ok(a)
    }
    fn short(&mut self) -> io::Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn word(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn long(&mut self) -> io::Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn timestamp(&mut self, change: bool, explicit: bool) -> io::Result<rustix::fs::Timespec> {
        let sec = self.long()? as i64;
        let nsec = self.long()?;
        let tv_nsec = if !change {
            rustix::fs::UTIME_OMIT
        } else if !explicit {
            rustix::fs::UTIME_NOW
        } else if nsec < 1_000_000_000 {
            nsec as _
        } else {
            return Err(ErrorKind::InvalidInput.into());
        };
        Ok(rustix::fs::Timespec {
            tv_sec: sec,
            tv_nsec,
        })
    }
    fn string(&mut self) -> io::Result<&'a str> {
        let n = self.short()?;
        std::str::from_utf8(self.take(n as usize)?).map_err(|_| ErrorKind::InvalidData.into())
    }
    fn name(&mut self) -> io::Result<&'a str> {
        let s = self.string()?;
        if s.is_empty() || s == "." || s == ".." || s.contains(['/', '\0']) {
            return Err(ErrorKind::InvalidInput.into());
        }
        Ok(s)
    }
}
fn string(out: &mut Vec<u8>, v: &[u8]) -> io::Result<()> {
    out.extend(
        u16::try_from(v.len())
            .map_err(|_| ErrorKind::InvalidInput)?
            .to_le_bytes(),
    );
    out.extend(v);
    Ok(())
}
fn qid(out: &mut Vec<u8>, m: &Metadata) {
    out.push(if m.is_dir() {
        128
    } else if m.is_symlink() {
        2
    } else {
        0
    });
    out.extend((m.mtime() as u32 ^ m.mtime_nsec() as u32).to_le_bytes());
    out.extend(m.ino().to_le_bytes());
}
struct Fid {
    export: usize,
    path: PathBuf,
    file: Option<File>,
    write_allowed: bool,
    ino: u64,
    dev: u64,
}
impl Fid {
    fn new(export: usize, path: PathBuf, m: &Metadata) -> Self {
        Self {
            export,
            path,
            file: None,
            write_allowed: false,
            ino: m.ino(),
            dev: m.dev(),
        }
    }
}
pub(super) struct Server {
    exports: Arc<Vec<Export>>,
    fids: HashMap<u32, Fid>,
    buf: Vec<u8>,
    msize: usize,
    export: Option<usize>,
    unix: bool,
}
impl Server {
    pub fn new(exports: Arc<Vec<Export>>, export: Option<usize>) -> Self {
        Self {
            exports,
            fids: HashMap::new(),
            buf: vec![],
            msize: MAX,
            export,
            unix: false,
        }
    }
    fn lookup(&self, id: u32) -> io::Result<(&Fid, &Export, Metadata)> {
        let f = self.fids.get(&id).ok_or(ErrorKind::NotFound)?;
        let e = &self.exports[f.export];
        let m = e.root.symlink_metadata(&f.path)?;
        if (m.ino(), m.dev()) != (f.ino, f.dev) {
            return Err(Error::from_raw_os_error(libc::ESTALE));
        }
        Ok((f, e, m))
    }
    fn rename(&mut self, export: usize, from: PathBuf, to: PathBuf) -> io::Result<()> {
        let e = &self.exports[export];
        e.root.rename(&from, &e.root, &to)?;
        for fid in self.fids.values_mut().filter(|x| x.export == export) {
            if let Ok(rest) = fid.path.strip_prefix(&from) {
                fid.path = if rest.as_os_str().is_empty() {
                    to.clone()
                } else {
                    to.join(rest)
                };
            }
        }
        Ok(())
    }
    fn open_fid(
        &mut self,
        id: u32,
        name: Option<&str>,
        flags: u32,
        mode: u32,
        out: &mut Vec<u8>,
    ) -> io::Result<()> {
        let (f, e, m) = self.lookup(id)?;
        let path = if let Some(name) = name {
            if !m.is_dir() {
                return Err(ErrorKind::NotADirectory.into());
            }
            f.path.join(name)
        } else {
            f.path.clone()
        };
        let writable = flags & 3 != 0;
        if name.is_some() || writable || flags & 512 != 0 {
            e.writable()?
        }
        if name.is_none() && !m.is_dir() && !m.is_file() {
            return Err(ErrorKind::PermissionDenied.into());
        }
        let mut opts = OpenOptions::new();
        opts.read(flags & 3 != 1)
            .write(writable || name.is_some())
            .truncate(flags & 512 != 0)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        if name.is_some() {
            opts.create_new(true).mode(mode);
        }
        let file = e.root.open_with(&path, &opts)?;
        let meta = file.metadata()?;
        qid(out, &meta);
        out.extend(0u32.to_le_bytes());
        let mut new = Fid::new(f.export, path, &meta);
        new.file = Some(file.into_std());
        new.write_allowed = writable;
        self.fids.insert(id, new);
        Ok(())
    }
    fn vacant(&self, id: u32) -> io::Result<()> {
        if self.fids.contains_key(&id) {
            return Err(ErrorKind::AlreadyExists.into());
        }
        if self.fids.len() >= 8192 {
            return Err(Error::from_raw_os_error(libc::EMFILE));
        }
        Ok(())
    }
    pub fn receive(&mut self, data: &[u8], output: &mut Vec<u8>) -> io::Result<()> {
        self.buf.extend(data);
        while self.buf.len() >= 4 {
            let n = u32::from_le_bytes(self.buf[..4].try_into().unwrap()) as usize;
            if !(7..=self.msize).contains(&n) {
                return Err(ErrorKind::InvalidData.into());
            }
            if self.buf.len() < n {
                break;
            }
            let frame: Vec<_> = self.buf.drain(..n).collect();
            let mut response = vec![0, 0, 0, 0, frame[4].wrapping_add(1), frame[5], frame[6]];
            if let Err(err) = self.handle(frame[4], Fields(&frame[7..]), &mut response) {
                response.truncate(7);
                if self.unix {
                    response[4] = 107; // Rerror
                    string(&mut response, err.to_string().as_bytes())?;
                    response.extend(unix::netbsd_errno(&err).to_le_bytes());
                } else {
                    response[4] = 7;
                    response.extend(linux_errno(err).to_le_bytes());
                }
            }
            let size = response.len() as u32;
            response[..4].copy_from_slice(&size.to_le_bytes());
            output.extend(response);
        }
        Ok(())
    }
    fn handle(&mut self, op: u8, mut r: Fields<'_>, out: &mut Vec<u8>) -> io::Result<()> {
        match op {
            T_VERSION => {
                let n = r.word()? as usize;
                let version = r.string()?;
                if n < 256 {
                    return Err(ErrorKind::InvalidInput.into());
                }
                self.msize = n.min(MAX);
                self.fids.clear();
                self.unix = self.export.is_some() && version == "9P2000.u";
                out.extend((self.msize as u32).to_le_bytes());
                string(
                    out,
                    if self.unix {
                        b"9P2000.u"
                    } else if version == "9P2000.L" {
                        b"9P2000.L"
                    } else {
                        b"unknown"
                    },
                )?;
            }
            T_ATTACH => {
                let id = r.word()?;
                self.vacant(id)?;
                r.word()?;
                r.string()?;
                let name = r.string()?;
                let index = if let Some(index) = self.export {
                    if !name.is_empty() {
                        return Err(ErrorKind::NotFound.into());
                    }
                    index
                } else {
                    self.exports
                        .iter()
                        .position(|e| e.name == name)
                        .ok_or(ErrorKind::NotFound)?
                };
                let m = self.exports[index].root.dir_metadata()?;
                qid(out, &m);
                self.fids.insert(id, Fid::new(index, ".".into(), &m));
            }
            T_FLUSH => {} // Requests complete synchronously, so a flush has no outstanding operation.
            T_WALK => {
                let id = r.word()?;
                let new = r.word()?;
                let count = r.short()?;
                if id != new {
                    self.vacant(new)?
                }
                let (f, e, mut m) = self.lookup(id)?;
                let mut path = f.path.clone();
                let mut walked = 0u16;
                out.extend([0, 0]);
                for _ in 0..count {
                    let name = r.string()?;
                    if !m.is_dir() {
                        if walked == 0 {
                            return Err(ErrorKind::NotADirectory.into());
                        }
                        break;
                    }
                    let mut next = path.clone();
                    match name {
                        ".." => {
                            next.pop();
                            if next.as_os_str().is_empty() {
                                next = ".".into()
                            }
                        }
                        "." => {}
                        n if !n.is_empty() && !n.contains(['/', '\0']) => next.push(n),
                        _ => return Err(ErrorKind::InvalidInput.into()),
                    }
                    match e.root.symlink_metadata(&next) {
                        Ok(meta) => m = meta,
                        Err(_) if walked > 0 => break,
                        Err(err) => return Err(err),
                    }
                    path = next;
                    qid(out, &m);
                    walked += 1;
                }
                out[7..9].copy_from_slice(&walked.to_le_bytes());
                if walked == count {
                    let fid = Fid::new(f.export, path, &m);
                    self.fids.insert(new, fid);
                }
            }
            T_STATFS => {
                let (_, e, _) = self.lookup(r.word()?)?;
                let info = rustix::fs::fstatvfs(&e.root)?;
                out.extend(0x01021997u32.to_le_bytes());
                out.extend((info.f_frsize as u32).to_le_bytes());
                for v in [
                    info.f_blocks,
                    info.f_bfree,
                    info.f_bavail,
                    info.f_files,
                    info.f_ffree,
                    info.f_fsid,
                ] {
                    out.extend(v.to_le_bytes());
                }
                out.extend((info.f_namemax as u32).to_le_bytes());
            }
            T_SYMLINK => {
                let (f, e, _) = self.lookup(r.word()?)?;
                e.writable()?;
                let path = f.path.join(r.name()?);
                e.root.symlink_contents(r.string()?, &path)?;
                qid(out, &e.root.symlink_metadata(path)?);
            }
            T_LINK => {
                let (dir, e, _) = self.lookup(r.word()?)?;
                e.writable()?;
                let (file, _, m) = self.lookup(r.word()?)?;
                if dir.export != file.export {
                    return Err(Error::from_raw_os_error(libc::EXDEV));
                }
                if !m.is_file() {
                    return Err(ErrorKind::PermissionDenied.into());
                }
                e.root
                    .hard_link(&file.path, &e.root, dir.path.join(r.name()?))?;
            }
            T_GETATTR => {
                let id = r.word()?;
                let (_, _, m) = self.lookup(id)?;
                out.extend(0x7ffu64.to_le_bytes());
                qid(out, &m);
                for v in [m.mode(), m.uid(), m.gid()] {
                    out.extend(v.to_le_bytes())
                }
                for v in [
                    m.nlink(),
                    m.rdev(),
                    m.len(),
                    m.blksize(),
                    m.blocks(),
                    m.atime() as u64,
                    m.atime_nsec() as u64,
                    m.mtime() as u64,
                    m.mtime_nsec() as u64,
                    m.ctime() as u64,
                    m.ctime_nsec() as u64,
                    0,
                    0,
                    0,
                    0,
                ] {
                    out.extend(v.to_le_bytes())
                }
            }
            T_OPEN | T_CREATE | T_REMOVE | T_STAT | T_WSTAT if self.unix => {
                return self.unix_request(op, r, out);
            }
            T_LOPEN | T_LCREATE => {
                let id = r.word()?;
                let name = if op == T_LCREATE {
                    Some(r.name()?)
                } else {
                    None
                };
                let flags = r.word()?;
                let mode = if name.is_some() { r.word()? & 0o777 } else { 0 };
                self.open_fid(id, name, flags, mode, out)?;
            }
            T_READ | T_WRITE | T_FSYNC => {
                let id = r.word()?;
                let f = self.fids.get(&id).ok_or(ErrorKind::NotFound)?;
                let file = f.file.as_ref().ok_or(ErrorKind::InvalidInput)?;
                if op == T_FSYNC {
                    file.sync_all()?
                } else {
                    let offset = r.long()?;
                    let count = r.word()? as usize;
                    if op == T_READ && self.unix && file.metadata()?.is_dir() {
                        self.unix_readdir(id, offset, count, out)?;
                    } else if op == T_READ {
                        let mut data = vec![0; count.min(self.msize - 11)];
                        let n = file.read_at(&mut data, offset)?;
                        out.extend((n as u32).to_le_bytes());
                        out.extend(&data[..n]);
                    } else {
                        self.exports[f.export].writable()?;
                        if !f.write_allowed {
                            return Err(ErrorKind::PermissionDenied.into());
                        }
                        let n = file.write_at(r.take(count)?, offset)?;
                        out.extend((n as u32).to_le_bytes());
                    }
                }
            }
            T_CLUNK => {
                self.fids.remove(&r.word()?).ok_or(ErrorKind::NotFound)?;
            }
            T_READDIR => {
                let (f, e, _) = self.lookup(r.word()?)?;
                let offset = r.long()?;
                let count = (r.word()? as usize).min(self.msize - 11);
                out.extend([0; 4]);
                for (i, entry) in e
                    .root
                    .read_dir(&f.path)?
                    .enumerate()
                    .skip(usize::try_from(offset).unwrap_or(usize::MAX))
                {
                    let entry = entry?;
                    let name = entry.file_name();
                    let bytes = name.as_bytes();
                    if out.len() - 11 + 24 + bytes.len() > count {
                        break;
                    }
                    let m = e.root.symlink_metadata(f.path.join(&name))?;
                    qid(out, &m);
                    out.extend((i as u64 + 1).to_le_bytes());
                    out.push((m.mode() >> 12) as u8);
                    string(out, bytes)?;
                }
                let size = (out.len() - 11) as u32;
                out[7..11].copy_from_slice(&size.to_le_bytes());
            }
            T_MKDIR => {
                let (f, e, _) = self.lookup(r.word()?)?;
                e.writable()?;
                let path = f.path.join(r.name()?);
                let mode = r.word()? & 0o777;
                use cap_std::fs::{DirBuilder, DirBuilderExt};
                let mut builder = DirBuilder::new();
                builder.mode(mode);
                e.root.create_dir_with(&path, &builder)?;
                qid(out, &e.root.symlink_metadata(path)?);
            }
            T_UNLINKAT => {
                let (f, e, _) = self.lookup(r.word()?)?;
                e.writable()?;
                let path = f.path.join(r.name()?);
                if r.word()? & 0x200 != 0 {
                    e.root.remove_dir(path)?
                } else {
                    e.root.remove_file(path)?
                }
            }
            T_RENAMEAT => {
                let (f, e, _) = self.lookup(r.word()?)?;
                e.writable()?;
                let from = f.path.join(r.name()?);
                let (g, _, _) = self.lookup(r.word()?)?;
                if f.export != g.export {
                    return Err(Error::from_raw_os_error(libc::EXDEV));
                }
                let to = g.path.join(r.name()?);
                self.rename(f.export, from, to)?;
            }
            T_READLINK => {
                let (f, e, _) = self.lookup(r.word()?)?;
                let link = e.root.read_link_contents(&f.path)?;
                string(out, link.as_os_str().as_bytes())?;
            }
            T_SETATTR => {
                let (f, e, m) = self.lookup(r.word()?)?;
                e.writable()?;
                let mask = r.word()?;
                let mode = r.word()?;
                let uid = r.word()?;
                let gid = r.word()?;
                let size = r.long()?;
                let atime = r.timestamp(mask & 16 != 0, mask & 128 != 0)?;
                let mtime = r.timestamp(mask & 32 != 0, mask & 256 != 0)?;
                if mask & !0x1ff != 0
                    || mask & 2 != 0 && uid != m.uid()
                    || mask & 4 != 0 && gid != m.gid()
                {
                    return Err(ErrorKind::Unsupported.into());
                }
                if mask & 8 != 0 {
                    if !m.is_file() {
                        return Err(ErrorKind::InvalidInput.into());
                    }
                    let file = e.root.open_with(
                        &f.path,
                        OpenOptions::new()
                            .write(true)
                            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK),
                    )?;
                    file.set_len(size)?
                }
                if mask & (16 | 32) != 0 {
                    if !m.is_file() && !m.is_dir() {
                        return Err(ErrorKind::Unsupported.into());
                    }
                    let reopened;
                    let file = match &f.file {
                        Some(file) => file,
                        None => {
                            reopened = e
                                .root
                                .open_with(
                                    &f.path,
                                    OpenOptions::new()
                                        .read(true)
                                        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK),
                                )?
                                .into_std();
                            &reopened
                        }
                    };
                    rustix::fs::futimens(
                        file,
                        &rustix::fs::Timestamps {
                            last_access: atime,
                            last_modification: mtime,
                        },
                    )?;
                }
                if mask & 1 != 0 {
                    e.root
                        .set_permissions(&f.path, Permissions::from_mode(mode & 0o777))?
                }
            }
            _ => return Err(ErrorKind::Unsupported.into()),
        }
        Ok(())
    }
}
fn linux_errno(e: Error) -> u32 {
    match e.kind() {
        ErrorKind::NotFound => 2,
        ErrorKind::PermissionDenied => 13,
        ErrorKind::AlreadyExists => 17,
        ErrorKind::NotADirectory => 20,
        ErrorKind::IsADirectory => 21,
        ErrorKind::ReadOnlyFilesystem => 30,
        ErrorKind::DirectoryNotEmpty => 39,
        ErrorKind::Unsupported => 95,
        ErrorKind::InvalidInput | ErrorKind::InvalidData | ErrorKind::UnexpectedEof => 22,
        _ if e.raw_os_error() == Some(libc::ESTALE) => 116,
        _ if e.raw_os_error() == Some(libc::EXDEV) => 18,
        _ => 5,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cap_std::{ambient_authority, fs::Dir};

    #[test]
    fn readonly_and_walk_are_enforced_by_the_server() {
        let dir = tempfile::tempdir().unwrap();
        let root = Dir::open_ambient_dir(dir.path(), ambient_authority()).unwrap();
        let export = Export {
            root,
            guest: "/mnt".into(),
            name: "fs0".into(),
            ro: true,
        };
        let mut server = Server::new(Arc::new(vec![export]), None);
        let mut attach = Vec::from(1u32.to_le_bytes());
        attach.extend(u32::MAX.to_le_bytes());
        string(&mut attach, b"root").unwrap();
        string(&mut attach, b"fs0").unwrap();
        attach.extend(0u32.to_le_bytes());
        server
            .handle(T_ATTACH, Fields(&attach), &mut vec![0; 7])
            .unwrap();
        let mut mkdir = Vec::from(1u32.to_le_bytes());
        string(&mut mkdir, b"new").unwrap();
        assert_eq!(
            server
                .handle(T_MKDIR, Fields(&mkdir), &mut vec![0; 7])
                .unwrap_err()
                .kind(),
            ErrorKind::ReadOnlyFilesystem
        );
        let mut walk = Vec::from(1u32.to_le_bytes());
        walk.extend(2u32.to_le_bytes());
        walk.extend(1u16.to_le_bytes());
        string(&mut walk, b"../outside").unwrap();
        assert!(
            server
                .handle(T_WALK, Fields(&walk), &mut vec![0; 7])
                .is_err()
        );
        assert!(!dir.path().join("new").exists());
    }
}
