// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use super::*;
use std::{
    io::{BufWriter, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    sync::Mutex,
    time::Duration,
};

/// Synchronous adapter for the native guest's positional disk callbacks.
pub struct Client {
    stream: Mutex<Option<BufWriter<TcpStream>>>,
    size: u64,
}

impl Client {
    pub fn connect(authority: &str, writable: bool) -> io::Result<Self> {
        Self::connect_with_token(authority, writable, None)
    }
    pub fn connect_with_token(
        authority: &str,
        writable: bool,
        token: Option<&str>,
    ) -> io::Result<Self> {
        if token.is_some_and(|v| v.len() != 64 || !v.bytes().all(|c| c.is_ascii_hexdigit())) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let deadline = Duration::from_secs(10);
        let mut last = io::Error::new(io::ErrorKind::InvalidInput, "expected host:port");
        for addr in authority.to_socket_addrs()? {
            let mut stream = match TcpStream::connect_timeout(&addr, deadline) {
                Ok(stream) => stream,
                Err(e) => {
                    last = e;
                    continue;
                }
            };
            stream.set_nodelay(true)?;
            stream.set_read_timeout(Some(Duration::from_secs(30)))?;
            stream.set_write_timeout(Some(Duration::from_secs(30)))?;
            let mut request = [0; 9];
            request[..8].copy_from_slice(MAGIC);
            request[8] = u8::from(writable);
            if let Some(token) = token {
                stream.write_all(token.as_bytes())?;
            }
            stream.write_all(&request)?;
            let mut hello = [0; 17];
            stream.read_exact(&mut hello)?;
            if &hello[..8] != MAGIC {
                return Err(io::ErrorKind::InvalidData.into());
            }
            check(hello[8])?;
            return Ok(Self {
                size: u64::from_be_bytes(hello[9..].try_into().unwrap()),
                stream: Mutex::new(Some(BufWriter::with_capacity(16 * 1024, stream))),
            });
        }
        Err(last)
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    fn range(&self, offset: u64, len: usize) -> io::Result<()> {
        if offset
            .checked_add(len as u64)
            .is_none_or(|end| end > self.size)
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(())
    }

    fn request(&self, op: u8, offset: u64, input: &[u8], output: &mut [u8]) -> io::Result<()> {
        let mut slot = self
            .stream
            .lock()
            .map_err(|_| io::Error::other("disk lock poisoned"))?;
        let stream = slot.as_mut().ok_or(io::ErrorKind::NotConnected)?;
        let mut header = [0; 13];
        header[0] = op;
        header[1..9].copy_from_slice(&offset.to_be_bytes());
        header[9..].copy_from_slice(&(input.len().max(output.len()) as u32).to_be_bytes());
        let exchange = (|| -> io::Result<u8> {
            stream.write_all(&header)?;
            stream.write_all(input)?;
            stream.flush()?;
            let mut status = [0];
            stream.get_mut().read_exact(&mut status)?;
            if status[0] == OK {
                stream.get_mut().read_exact(output)?;
            }
            Ok(status[0])
        })();
        match exchange {
            Ok(status) => check(status),
            Err(error) => {
                // Discard pending bytes. Dropping a BufWriter directly retries a failed write.
                if let Some(writer) = slot.take() {
                    drop(writer.into_parts());
                }
                Err(error)
            }
        }
    }
    pub fn read(&self, mut offset: u64, data: &mut [u8]) -> io::Result<()> {
        self.range(offset, data.len())?;
        for chunk in data.chunks_mut(MAX) {
            self.request(READ, offset, &[], chunk)?;
            offset += chunk.len() as u64;
        }
        Ok(())
    }
    pub fn write(&self, mut offset: u64, data: &[u8]) -> io::Result<()> {
        self.range(offset, data.len())?;
        for chunk in data.chunks(MAX) {
            self.request(WRITE, offset, chunk, &mut [])?;
            offset += chunk.len() as u64;
        }
        Ok(())
    }
    pub fn flush(&self) -> io::Result<()> {
        self.request(FLUSH, 0, &[], &mut [])
    }
}
