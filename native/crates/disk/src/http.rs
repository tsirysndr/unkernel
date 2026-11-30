// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use std::{
    collections::VecDeque,
    io::{self, Read},
    sync::Mutex,
    time::Duration,
};
use ureq::{Agent, Body, http::Response};

const BLOCK: u64 = 65536;
const CACHE_BLOCKS: usize = 128;

pub fn is_url(path: &std::path::Path) -> bool {
    path.to_str()
        .is_some_and(|s| s.starts_with("https://") || s.starts_with("http://"))
}

fn agent() -> Agent {
    Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(120)))
        .build()
        .into()
}

pub fn download(url: &str, to: &mut impl io::Write) -> io::Result<u64> {
    let response = agent()
        .get(url)
        .header("Accept-Encoding", "identity")
        .call()
        .map_err(io::Error::other)?;
    if response.status() != 200 {
        return Err(io::Error::other("expected a complete HTTP response"));
    }
    io::copy(&mut response.into_body().into_reader(), to)
}

pub struct Remote {
    url: String,
    agent: Agent,
    validator: Option<String>,
    pub size: u64,
    cache: Mutex<VecDeque<(u64, Vec<u8>)>>,
}

fn content_range(response: &Response<Body>, start: u64, end: u64) -> io::Result<u64> {
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid HTTP byte range response",
        )
    };
    if response.status() != 206 {
        return Err(invalid());
    }
    let value = response
        .headers()
        .get("Content-Range")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(invalid)?;
    let (range, size) = value.split_once('/').ok_or_else(invalid)?;
    let size: u64 = size.parse().map_err(|_| invalid())?;
    if range != format!("bytes {start}-{end}") || end >= size {
        return Err(invalid());
    }
    Ok(size)
}

impl Remote {
    pub fn open(url: &str) -> io::Result<Self> {
        let agent = agent();
        let mut response = agent
            .get(url)
            .header("Range", "bytes=0-0")
            .header("Accept-Encoding", "identity")
            .call()
            .map_err(io::Error::other)?;
        let size = content_range(&response, 0, 0)?;
        let headers = response.headers();
        let validator = headers
            .get("ETag")
            .and_then(|v| v.to_str().ok())
            .filter(|s| !s.starts_with("W/"))
            .or_else(|| headers.get("Last-Modified").and_then(|v| v.to_str().ok()))
            .map(str::to_owned);
        response.body_mut().as_reader().read_exact(&mut [0])?;
        Ok(Self {
            url: url.into(),
            agent,
            size,
            validator,
            cache: Default::default(),
        })
    }

    pub fn read(&self, mut out: &mut [u8], mut at: u64) -> io::Result<()> {
        let mut cache = self
            .cache
            .lock()
            .map_err(|_| io::Error::other("HTTP disk cache poisoned"))?;
        while !out.is_empty() {
            let start = at / BLOCK * BLOCK;
            let pos = cache.iter().position(|(base, _)| *base == start);
            if let Some(pos) = pos {
                if pos != 0 {
                    let entry = cache.remove(pos).unwrap();
                    cache.push_front(entry);
                }
            } else {
                let len = (self.size - start).min(BLOCK);
                let end = start + len - 1;
                let mut request = self
                    .agent
                    .get(&self.url)
                    .header("Accept-Encoding", "identity")
                    .header("Range", format!("bytes={start}-{end}"));
                if let Some(v) = &self.validator {
                    request = request.header("If-Range", v);
                }
                let mut response = request.call().map_err(io::Error::other)?;
                if content_range(&response, start, end)? != self.size {
                    return Err(io::Error::other("HTTP disk changed"));
                }
                let mut chunk = vec![0; len as usize];
                response.body_mut().as_reader().read_exact(&mut chunk)?;
                if cache.len() == CACHE_BLOCKS {
                    cache.pop_back();
                }
                cache.push_front((start, chunk));
            }
            let bytes = &cache[0].1[(at - start) as usize..];
            let n = bytes.len().min(out.len());
            out[..n].copy_from_slice(&bytes[..n]);
            at += n as u64;
            out = &mut out[n..];
        }
        Ok(())
    }
}
