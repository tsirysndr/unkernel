// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use anyhow::{Context, Result, bail, ensure};
use http_body_util::Full;
use hyper::{
    Request, Response,
    body::{Bytes, Incoming},
    client::conn::http1,
    header::HOST,
};
use hyper_util::rt::TokioIo;
use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::Path,
};
use unkernel_vsock::tty;

pub fn receive(stream: &mut UnixStream) -> Result<(u8, Vec<u8>)> {
    let mut header = [0; 4];
    stream
        .read_exact(&mut header)
        .context("guest session closed")?;
    let mut data = vec![0; usize::from(u16::from_le_bytes([header[2], header[3]]))];
    stream.read_exact(&mut data)?;
    Ok((header[0], data))
}

/// Start a Linux kwtty process or PTY, returning its framed stream after OPENED.
pub fn open(socket: &Path, request: &[u8]) -> Result<UnixStream> {
    let mut stream =
        UnixStream::connect(socket).with_context(|| format!("connect to {}", socket.display()))?;
    stream.write_all(request)?;
    let (kind, body) = receive(&mut stream)?;
    tty::opened(kind, &body)?;
    Ok(stream)
}

/// Connect to a TCP server on the guest's loopback. Read, write, and half-close
/// the returned byte stream directly. Works with Linux kwtty and BSD/XNU kwforward.
pub fn connect(socket: &Path, port: u16) -> Result<UnixStream> {
    ensure!(port != 0, "invalid TCP port");
    open(socket, &tty::open(&[], Some(port))?)
}

/// Send an HTTP/1.1 request over guest loopback. The URI authority sets the
/// Host header and port. The response body streams with normal backpressure.
pub async fn fetch(socket: &Path, mut request: Request<Full<Bytes>>) -> Result<Response<Incoming>> {
    ensure!(
        request.uri().scheme_str() == Some("http"),
        "expected an absolute http:// URI"
    );
    let authority = request
        .uri()
        .authority()
        .context("missing HTTP authority")?
        .clone();
    let port = authority.port_u16().unwrap_or(80);
    if !request.headers().contains_key(HOST) {
        request
            .headers_mut()
            .insert(HOST, authority.as_str().parse()?);
    }
    *request.uri_mut() = request
        .uri()
        .path_and_query()
        .map(|p| p.as_str())
        .unwrap_or("/")
        .parse()?;
    let path = socket.to_owned();
    let stream = tokio::task::spawn_blocking(move || connect(&path, port)).await??;
    stream.set_nonblocking(true)?;
    let io = TokioIo::new(tokio::net::UnixStream::from_std(stream)?);
    let (mut sender, connection) = http1::handshake(io).await?;
    tokio::spawn(connection);
    Ok(sender.send_request(request).await?)
}

pub fn exit_status(body: &[u8]) -> Result<u8> {
    match body {
        [0, status, _] => Ok(*status),
        [1, signal, _] => Ok(128u8.saturating_add(*signal)),
        _ => bail!("invalid kwtty exit status"),
    }
}

/// Execute an argv without a shell and collect both byte streams.
pub fn exec(
    socket: &Path,
    args: &[String],
    user: &str,
    cwd: Option<&str>,
    stdin: &[u8],
) -> Result<std::process::Output> {
    use std::os::unix::process::ExitStatusExt;
    let request = tty::process(args, user, cwd, None, None, None)?;
    let mut reader = open(socket, &request)?;
    let mut writer = reader.try_clone()?;
    std::thread::scope(|scope| {
        let sending = scope.spawn(move || -> std::io::Result<()> {
            for chunk in stdin.chunks(8192) {
                let [lo, hi] = (chunk.len() as u16).to_le_bytes();
                writer.write_all(&[2, 0, lo, hi])?;
                writer.write_all(chunk)?;
            }
            writer.write_all(&[7, 0, 0, 0])
        });
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let result = (|| loop {
            let (kind, body) = receive(&mut reader)?;
            match kind {
                2 => stdout.extend(body),
                8 => stderr.extend(body),
                5 => bail!("kwtty: {}", String::from_utf8_lossy(&body)),
                4 => {
                    let code = exit_status(&body)?;
                    let raw = if body[0] == 0 {
                        i32::from(code) << 8
                    } else {
                        i32::from(body[1]) | if body[2] != 0 { 128 } else { 0 }
                    };
                    break Ok(std::process::Output {
                        stdout,
                        stderr,
                        status: std::process::ExitStatus::from_raw(raw),
                    });
                }
                _ => bail!("unexpected kwtty frame {kind}"),
            }
        })();
        // The program can exit without consuming all of its input.
        let _ = reader.shutdown(std::net::Shutdown::Both);
        sending
            .join()
            .map_err(|_| anyhow::anyhow!("stdin sender panicked"))?
            .ok();
        result
    })
}

pub mod branch;
