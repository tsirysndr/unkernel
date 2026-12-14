// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use std::{
    io::{self, ErrorKind},
    os::unix::fs::FileExt,
    path::Path,
};
use tokio::net::TcpListener;
use unkernel_disk::{Disk, open_data};
use unkernel_remote_disk::{FileBackend, serve};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn guest_attach_persistence_and_private_overlay() -> io::Result<()> {
    let image = tempfile::NamedTempFile::new()?;
    let len = (1 << 20) + 19;
    image.as_file().set_len(len)?;
    let listen = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("ukdisk://{}", listen.local_addr()?);
    tokio::spawn(serve(listen, FileBackend::open(image.path(), true)?));
    tokio::task::spawn_blocking(move || {
        let mut writer = open_data(Path::new(&url), false, None, None).map_err(io::Error::other)?;
        assert_eq!(
            Disk::open(&url, false, false).err().unwrap().kind(),
            ErrorKind::ResourceBusy
        );
        let data = vec![0xa5; len as usize];
        writer.write(&data, 0)?;
        writer.flush()?;
        let mut copied = vec![0; data.len()];
        image.as_file().read_exact_at(&mut copied, 0)?;
        assert_eq!(copied, data);
        let mut reader = Disk::open(&url, true, false)?;
        assert_eq!(reader.size(), len);
        copied.fill(0);
        reader.read(&mut copied, 0)?;
        assert_eq!(copied, data);
        assert_eq!(
            reader.write(&[1], 0).unwrap_err().kind(),
            ErrorKind::PermissionDenied
        );
        let mut branch = Disk::open(&url, false, true)?;
        branch.write(&[1, 2, 3], 4095)?;
        branch.flush()?;
        let mut bytes = [0; 3];
        branch.read(&mut bytes, 4095)?;
        assert_eq!(bytes, [1, 2, 3]);
        reader.read(&mut bytes, 4095)?;
        assert_eq!(bytes, [0xa5; 3]);
        assert!(branch.write(&[1], u64::MAX).is_err());
        Ok(())
    })
    .await?
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn readonly_export_can_back_a_writable_snapshot() -> io::Result<()> {
    let image = tempfile::NamedTempFile::new()?;
    image.as_file().set_len(511)?;
    let listen = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("ukdisk://{}", listen.local_addr()?);
    tokio::spawn(serve(listen, FileBackend::open(image.path(), false)?));
    tokio::task::spawn_blocking(move || {
        assert_eq!(
            Disk::open(&url, false, false).err().unwrap().kind(),
            ErrorKind::PermissionDenied
        );
        let mut branch = Disk::open(&url, false, true)?;
        branch.write(&[5], 510)?;
        let mut byte = [0];
        branch.read(&mut byte, 510)?;
        assert_eq!(byte, [5]);
        Ok(())
    })
    .await?
}
