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
    /// Exclusively create a blank S3 volume of this size in bytes.
    #[arg(long, requires = "write")]
    create_size: Option<u64>,
}

impl Export {
    #[cfg(feature = "s3")]
    pub async fn s3(&self) -> io::Result<Option<unkernel_remote_disk::S3Backend>> {
        match self.image.to_str().filter(|s| s.starts_with("s3://")) {
            Some(uri) => Ok(Some(
                unkernel_remote_disk::S3Backend::open(uri, self.write, self.create_size).await?,
            )),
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
        if self.create_size.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "--create-size requires an S3 volume",
            ));
        }
        FileBackend::open(&self.image, self.write)
    }
}
