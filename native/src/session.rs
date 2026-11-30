// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use anyhow::{Context, Result, bail, ensure};
use std::{
    fs,
    io::{self, Read, Write},
    net::Shutdown,
    os::unix::{
        fs::MetadataExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
};
use unkernel_vsock::tty;

pub struct SocketPath {
    path: PathBuf,
    inode: u64,
    device: u64,
}

impl Drop for SocketPath {
    fn drop(&mut self) {
        if fs::symlink_metadata(&self.path)
            .is_ok_and(|m| m.ino() == self.inode && m.dev() == self.device)
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub fn listen(path: PathBuf) -> Result<(SocketPath, UnixListener)> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let dir = fs::metadata(parent)?;
    ensure!(
        dir.is_dir() && dir.uid() == rustix::process::geteuid().as_raw() && dir.mode() & 0o077 == 0,
        "--control needs a socket in a private directory owned by you (mode 0700)"
    );
    let listener = UnixListener::bind(&path).with_context(|| format!("bind {}", path.display()))?;
    let meta = fs::symlink_metadata(&path)?;
    Ok((
        SocketPath {
            path,
            inode: meta.ino(),
            device: meta.dev(),
        },
        listener,
    ))
}

#[derive(clap::Args)]
pub struct Exec {
    /// Socket supplied to the running VM's --control option.
    #[arg(long)]
    socket: PathBuf,
    /// Guest account (defaults to the account selected by kwtty).
    #[arg(long, default_value = "")]
    user: String,
    /// Working directory inside the guest.
    #[arg(long)]
    cwd: Option<String>,
    /// Allocate a pseudo-terminal.
    #[arg(short = 't', long)]
    pty: bool,
    /// Name this live PTY so another client can take it over.
    #[arg(long, conflicts_with = "attach")]
    session: Option<String>,
    /// Reattach to a detached PTY and replay recent output.
    #[arg(long, conflicts_with_all=["args", "cwd", "user"])]
    attach: Option<String>,
    /// Guest executable and arguments. Omit to start the login shell.
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    args: Vec<String>,
}

fn input(stream: &mut UnixStream, pty: bool) -> io::Result<()> {
    let mut stdin = io::stdin().lock();
    let mut buf = [0; 8192];
    loop {
        let n = stdin.read(&mut buf)?;
        if n == 0 {
            if !pty {
                stream.write_all(&[7, 0, 0, 0])?;
            }
            return Ok(());
        }
        let len = (n as u16).to_le_bytes();
        stream.write_all(&[2, 0, len[0], len[1]])?;
        stream.write_all(&buf[..n])?;
    }
}

impl Exec {
    pub fn run(self) -> Result<u8> {
        let pty = self.pty || self.session.is_some() || self.attach.is_some();
        let size = pty.then(|| unkernel_console::terminal_size().unwrap_or(24 << 16 | 80));
        let request = tty::process(
            &self.args,
            &self.user,
            self.cwd.as_deref(),
            size,
            self.session.as_deref(),
            self.attach.as_deref(),
        )?;
        let mut stream = unkernel_client::open(&self.socket, &request)?;
        let _term = if pty {
            Some(unkernel_console::Terminal::enter()?)
        } else {
            None
        };
        let mut writer = stream.try_clone()?;
        std::thread::spawn(move || {
            if input(&mut writer, pty).is_err() {
                let _ = writer.shutdown(Shutdown::Both);
            }
        });
        loop {
            let (kind, body) = unkernel_client::receive(&mut stream)?;
            match kind {
                2 => {
                    io::stdout().write_all(&body)?;
                    io::stdout().flush()?;
                }
                8 => {
                    io::stderr().write_all(&body)?;
                    io::stderr().flush()?;
                }
                4 => return unkernel_client::exit_status(&body),
                5 => bail!("kwtty: {}", String::from_utf8_lossy(&body)),
                _ => bail!("unexpected kwtty frame {kind}"),
            }
        }
    }
}
