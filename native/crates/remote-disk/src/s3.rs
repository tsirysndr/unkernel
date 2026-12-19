// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use crate::Backend;
use object_store::{
    ObjectStore, PutMode, UpdateVersion,
    aws::{AmazonS3Builder, S3ConditionalPut},
    path::Path,
};
use std::{io, sync::Arc};

// Part of the on-disk format. Changing the chunk size requires a new version.
const MAGIC: &[u8; 8] = b"UKS3VOL1";
const CHUNK: usize = 64 * 1024;

/// A sparse, write-through volume under one bucket prefix.
pub struct S3Backend {
    store: Arc<dyn ObjectStore>,
    chunks: Path,
    size: u64,
    writable: bool,
}

impl S3Backend {
    /// Open an existing volume, or exclusively create a blank one with the given byte size.
    pub async fn open(uri: &str, writable: bool, create_size: Option<u64>) -> io::Result<Self> {
        let (bucket, prefix) = uri
            .strip_prefix("s3://")
            .and_then(|s| s.split_once('/'))
            .filter(|(b, p)| !b.is_empty() && !p.trim_matches('/').is_empty())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "expected s3://bucket/volume-prefix",
                )
            })?;
        let path = Path::parse(prefix).map_err(io::Error::other)?;
        let store = AmazonS3Builder::from_env()
            .with_bucket_name(bucket)
            .with_conditional_put(S3ConditionalPut::ETagMatch)
            .build()?;
        Self::open_store(Arc::new(store), path, writable, create_size).await
    }

    async fn open_store(
        store: Arc<dyn ObjectStore>,
        prefix: Path,
        writable: bool,
        create_size: Option<u64>,
    ) -> io::Result<Self> {
        let manifest = prefix.child("volume");
        let meta = if let Some(size) = create_size {
            if !writable || size == 0 || size % 512 != 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "creation requires --write and a positive size divisible by 512",
                ));
            }
            // Refuse an existing volume even on endpoints that ignore conditional
            // PUT. The create-only PUT below closes the race on AWS S3 and R2.
            match store.head(&manifest).await {
                Ok(_) => {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "volume already exists",
                    ));
                }
                Err(object_store::Error::NotFound { .. }) => {}
                Err(error) => return Err(error.into()),
            }
            let mut bytes = [0; 32];
            bytes[..8].copy_from_slice(MAGIC);
            bytes[8..16].copy_from_slice(&size.to_be_bytes());
            getrandom::fill(&mut bytes[16..]).map_err(io::Error::other)?;
            store
                .put_opts(&manifest, bytes.to_vec().into(), PutMode::Create.into())
                .await?;
            bytes
        } else {
            let result = store.get(&manifest).await?;
            if result.meta.size != 32 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid volume manifest size",
                ));
            }
            result
                .bytes()
                .await?
                .as_ref()
                .try_into()
                .map_err(|_| io::ErrorKind::InvalidData)?
        };
        let size = u64::from_be_bytes(meta[8..16].try_into().unwrap());
        if &meta[..8] != MAGIC || size == 0 || size % 512 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid UKS3VOL1 volume manifest",
            ));
        }
        let id = u128::from_be_bytes(meta[16..].try_into().unwrap());
        Ok(Self {
            store,
            chunks: prefix.child(format!("{id:032x}")),
            size,
            writable,
        })
    }

    fn check_range(&self, offset: u64, len: usize) -> io::Result<()> {
        if offset > self.size || len as u64 > self.size - offset {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(())
    }

    fn key(&self, offset: u64) -> Path {
        self.chunks.child(format!("{:016x}", offset / CHUNK as u64))
    }
}

impl Backend for S3Backend {
    fn size(&self) -> u64 {
        self.size
    }
    fn writable(&self) -> bool {
        self.writable
    }

    async fn read(&self, mut offset: u64, mut buf: Vec<u8>) -> io::Result<Vec<u8>> {
        self.check_range(offset, buf.len())?;
        let mut dst = buf.as_mut_slice();
        while !dst.is_empty() {
            let start = (offset % CHUNK as u64) as usize;
            let n = dst.len().min(CHUNK - start);
            match self
                .store
                .get_range(&self.key(offset), start as u64..(start + n) as u64)
                .await
            {
                Ok(bytes) if bytes.len() == n => dst[..n].copy_from_slice(&bytes),
                Ok(_) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Err(object_store::Error::NotFound { .. }) => dst[..n].fill(0),
                Err(e) => return Err(e.into()),
            }
            offset += n as u64;
            dst = &mut dst[n..];
        }
        Ok(buf)
    }

    async fn write(&self, mut offset: u64, buf: Vec<u8>) -> io::Result<Vec<u8>> {
        if !self.writable {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.check_range(offset, buf.len())?;
        let mut src = buf.as_slice();
        while !src.is_empty() {
            let start = (offset % CHUNK as u64) as usize;
            let n = src.len().min(CHUNK - start);
            let key = self.key(offset);
            if n == CHUNK {
                self.store.put(&key, src[..n].to_vec().into()).await?;
            } else {
                let (mut chunk, mode) = match self.store.get(&key).await {
                    Ok(result) => {
                        if result.meta.size != CHUNK as u64 || result.meta.e_tag.is_none() {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                "invalid stored chunk",
                            ));
                        }
                        let version = UpdateVersion {
                            e_tag: result.meta.e_tag.clone(),
                            version: result.meta.version.clone(),
                        };
                        let data = result.bytes().await?;
                        if data.len() != CHUNK {
                            return Err(io::ErrorKind::UnexpectedEof.into());
                        }
                        (data.to_vec(), PutMode::Update(version))
                    }
                    Err(object_store::Error::NotFound { .. }) => (vec![0; CHUNK], PutMode::Create),
                    Err(e) => return Err(e.into()),
                };
                chunk[start..start + n].copy_from_slice(&src[..n]);
                self.store.put_opts(&key, chunk.into(), mode.into()).await?;
            }
            offset += n as u64;
            src = &src[n..];
        }
        Ok(buf)
    }

    async fn flush(&self) -> io::Result<()> {
        // The wire session awaits each PUT before acknowledging a write.
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use object_store::memory::InMemory;

    #[tokio::test]
    async fn sparse_volume_reopens_without_losing_untouched_bytes() {
        let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
        let prefix = Path::from("test/volume");
        let size = 2 * CHUNK as u64 + 512;
        let volume = S3Backend::open_store(store.clone(), prefix.clone(), true, Some(size))
            .await
            .unwrap();
        let mut expected = vec![0; size as usize];
        for (offset, data) in [
            (0, vec![7; CHUNK]),
            (CHUNK - 3, vec![2; 7]),
            (CHUNK + 1, vec![4; 2]),
            (size as usize - 1, vec![6]),
        ] {
            volume.write(offset as u64, data.clone()).await.unwrap();
            expected[offset..offset + data.len()].copy_from_slice(&data);
        }
        volume.flush().await.unwrap();
        assert!(volume.write(size, vec![2]).await.is_err());
        assert!(volume.read(u64::MAX, vec![0]).await.is_err());
        drop(volume);
        assert!(
            S3Backend::open_store(store.clone(), prefix.clone(), true, Some(size))
                .await
                .is_err()
        );
        let reader = S3Backend::open_store(store, prefix, false, None)
            .await
            .unwrap();
        assert_eq!(reader.size(), size);
        assert_eq!(
            reader.read(0, vec![99; size as usize]).await.unwrap(),
            expected
        );
        assert!(reader.write(0, vec![3]).await.is_err());
    }
}
