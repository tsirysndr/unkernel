// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use crate::Disk;
use anyhow::{Context, Result, ensure};
use flate2::read::MultiGzDecoder;
use std::{
    fs,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};
use tempfile::NamedTempFile;

pub fn open_data(
    path: &Path,
    snapshot: bool,
    template: Option<&Path>,
    embedded: Option<&[u8]>,
) -> Result<Disk> {
    match Disk::open(path, false, snapshot) {
        Ok(disk) => return Ok(disk),
        Err(e) if e.kind() == io::ErrorKind::NotFound && !crate::is_remote_disk(path) => {}
        Err(e) => return Err(e.into()),
    }

    let bytes;
    let source = match (template, embedded) {
        (None, Some(section)) => section,
        (file, _) => {
            let file = file.unwrap_or(Path::new("vendor/build/disk/kwdata.kwsparse.gz"));
            bytes = fs::read(file)
                .with_context(|| format!("read data disk template {}", file.display()))?;
            &bytes
        }
    };
    if snapshot {
        let mut image = tempfile::tempfile()?;
        unpack_source(source, &mut image)?;
        return Ok(Disk::from_file(image, false, true)?);
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temp = NamedTempFile::new_in(parent)?;
    unpack_source(source, temp.as_file_mut())?;
    temp.as_file().sync_all()?;
    match temp.persist_noclobber(path) {
        Ok(_) => {}
        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.error.into()),
    }
    Ok(Disk::open(path, false, snapshot)?)
}

fn unpack_source(source: &[u8], destination: &mut fs::File) -> Result<()> {
    if source.starts_with(&[0x1f, 0x8b]) {
        unpack(MultiGzDecoder::new(source), destination)
    } else {
        unpack(source, destination)
    }
}

// Only indexed blocks are present in the stream. Seeking over the others
// preserves holes in the raw image, even for a multi-gigabyte template.
fn unpack(mut input: impl Read, out: &mut fs::File) -> Result<()> {
    let mut header = [0u8; 24];
    input.read_exact(&mut header)?;
    ensure!(&header[..8] == b"KWSPARS1", "invalid kwsparse magic");
    let size = u64::from_le_bytes(header[8..16].try_into()?);
    let block = u32::from_le_bytes(header[16..20].try_into()?) as u64;
    let count = u32::from_le_bytes(header[20..24].try_into()?) as u64;
    ensure!(
        block >= 512 && block.is_power_of_two(),
        "invalid kwsparse block size"
    );
    ensure!(count <= size / block, "invalid kwsparse block count");
    let mut offsets = Vec::new();
    for _ in 0..count {
        let mut word = [0; 8];
        input.read_exact(&mut word)?;
        let index = u64::from_le_bytes(word);
        ensure!(index < size / block, "block outside kwsparse disk");
        let offset = index * block;
        ensure!(
            offsets.last().is_none_or(|last| *last < offset),
            "unordered kwsparse blocks"
        );
        offsets.push(offset);
    }
    out.set_len(size)?;
    for offset in offsets {
        out.seek(SeekFrom::Start(offset))?;
        ensure!(
            io::copy(&mut (&mut input).take(block), out)? == block,
            "truncated kwsparse block"
        );
    }
    ensure!(input.read(&mut [0])? == 0, "trailing kwsparse data");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn template() -> Vec<u8> {
        let mut encoded = b"KWSPARS1".to_vec();
        encoded.extend(1536u64.to_le_bytes());
        encoded.extend(512u32.to_le_bytes());
        encoded.extend(1u32.to_le_bytes());
        encoded.extend(1u64.to_le_bytes());
        encoded.extend([42; 512]);
        encoded
    }

    #[test]
    fn image_creation_is_sparse_and_existing_data_wins() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("data.img");
        let mut disk = open_data(&path, false, None, Some(&template()))?;
        let mut data = [0; 1536];
        disk.read(&mut data, 0)?;
        assert_eq!(data[..512], [0; 512]);
        assert_eq!(data[512..1024], [42; 512]);
        assert_eq!(data[1024..], [0; 512]);
        disk.write(&[7], 5)?;
        drop(disk);
        let disk = open_data(&path, false, Some(&dir.path().join("missing")), None)?;
        let mut marker = [0];
        disk.read(&mut marker, 5)?;
        assert_eq!(marker, [7]);
        Ok(())
    }

    #[test]
    fn ephemeral_data_does_not_create_or_modify_the_requested_image() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("data.img");
        let mut disk = open_data(&path, true, None, Some(&template()))?;
        disk.write(&[7], 512)?;
        let mut byte = [0];
        disk.read(&mut byte, 512)?;
        assert_eq!(byte, [7]);
        drop(disk);
        assert!(!path.exists());
        fs::write(&path, [42; 1024])?;
        open_data(&path, true, None, None)?.write(&[7], 512)?;
        assert_eq!(fs::read(&path)?, [42; 1024]);
        Ok(())
    }

    #[test]
    fn invalid_template_leaves_destination_available_for_retry() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("data.img");
        let mut data = template();
        data.pop();
        assert!(open_data(&path, false, None, Some(&data)).is_err());
        assert!(!path.exists());
        open_data(&path, false, None, Some(&template()))?;
        Ok(())
    }
}
