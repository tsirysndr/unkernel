// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use std::{io, path::PathBuf};
use unkernel_remote_disk::FileBackend;

#[derive(clap::Args)]
pub struct Export {
    /// Raw image path or s3://bucket/volume-prefix.
    image: PathBuf,
    #[arg(long)]
    write: bool,
    /// Persistent SSD cache directory for clean S3 chunks (one per writable volume).
    #[cfg(feature = "s3")]
    #[arg(long, requires = "write")]
    s3_cache: Option<PathBuf>,
    /// Disable speculative downloads when the S3 read cache is empty.
    #[cfg(feature = "s3")]
    #[arg(long, requires = "s3_cache")]
    no_s3_prefetch: bool,
    /// Maximum cached payload, in bytes, MiB, or GiB (default: 512MiB).
    #[cfg(feature = "s3")]
    #[arg(long,requires="s3_cache",value_parser=parse_size)]
    s3_cache_size: Option<u64>,
    /// Persistent local write-back journal directory for this S3 volume. Flush waits for upload.
    #[cfg(feature = "s3")]
    #[arg(long, requires = "write")]
    pub s3_journal: Option<PathBuf>,
    /// Create a blank S3 volume using UKDISK_DEFAULT_SIZE (default: 500GiB).
    #[arg(long, requires = "write", conflicts_with = "create_size")]
    create: bool,
    /// Create a blank S3 volume of this size (bytes, MiB, or GiB).
    #[arg(long, requires = "write", value_parser = parse_size)]
    create_size: Option<u64>,
}

fn parse_size(value: &str) -> Result<u64, String> {
    let (number, factor) = if let Some(n) = value.strip_suffix("GiB") {
        (n, 1 << 30)
    } else if let Some(n) = value.strip_suffix("MiB") {
        (n, 1 << 20)
    } else {
        (value, 1)
    };
    number
        .parse::<u64>()
        .ok()
        .and_then(|size| size.checked_mul(factor))
        .filter(|size| *size > 0 && size % 512 == 0)
        .ok_or_else(|| "expected a positive, sector-aligned size in bytes, MiB, or GiB".into())
}

impl Export {
    #[cfg(feature = "s3")]
    fn creation_size(&self) -> io::Result<Option<u64>> {
        if !self.create {
            return Ok(self.create_size);
        }
        let value = match std::env::var("UKDISK_DEFAULT_SIZE") {
            Ok(value) => value,
            Err(std::env::VarError::NotPresent) => "500GiB".into(),
            Err(e) => return Err(io::Error::new(io::ErrorKind::InvalidInput, e)),
        };
        parse_size(&value).map(Some).map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("UKDISK_DEFAULT_SIZE: {e}"),
            )
        })
    }

    #[cfg(feature = "s3")]
    pub async fn s3(&self) -> io::Result<Option<unkernel_remote_disk::S3Backend>> {
        match self.image.to_str().filter(|s| s.starts_with("s3://")) {
            Some(uri) => {
                let disk =
                    unkernel_remote_disk::S3Backend::open(uri, self.write, self.creation_size()?)
                        .await?;
                Ok(Some(if let Some(path) = &self.s3_cache {
                    disk.with_read_cache_options(
                        path,
                        self.s3_cache_size.unwrap_or(512 << 20),
                        !self.no_s3_prefetch,
                    )
                    .await?
                } else {
                    disk
                }))
            }
            None => Ok(None),
        }
    }

    pub fn file(&self) -> io::Result<FileBackend> {
        if self.image.to_str().is_some_and(|s| s.starts_with("s3://")) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "rebuild the provider with --features s3",
            ));
        }
        if self.create || self.create_size.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "creation requires an S3 volume",
            ));
        }
        #[cfg(feature = "s3")]
        if self.s3_journal.is_some() || self.s3_cache.is_some() {
            return Err(io::Error::other(
                "S3 cache and journal options require an S3 volume",
            ));
        }
        FileBackend::open(&self.image, self.write)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_capacity_and_rejects_overflow_and_partial_sectors() {
        assert_eq!(parse_size("500GiB"), Ok(536870912000));
        assert_eq!(parse_size("64MiB"), Ok(67108864));
        assert_eq!(parse_size("512"), Ok(512));
        for invalid in ["0", "513", "500GB", "18446744073709551615GiB", ""] {
            assert!(parse_size(invalid).is_err());
        }
    }
}
