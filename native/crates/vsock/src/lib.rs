// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

mod p9;
pub mod tty;
use anyhow::{Context, Result, bail, ensure};
use cap_std::{ambient_authority, fs::Dir};
use socket2::Socket;
use std::os::unix::net::UnixListener;
use std::{
    collections::{HashMap, VecDeque},
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, TcpListener},
    path::{Component, Path, PathBuf},
    str::FromStr,
    sync::Arc,
    time::{Duration, Instant},
};

const HEADER: usize = 44;
const WINDOW: u32 = 256 * 1024;
const REQUEST: u16 = 1;
const RESPONSE: u16 = 2;
const RESET: u16 = 3;
const SHUTDOWN: u16 = 4;
const DATA: u16 = 5;
const CREDIT: u16 = 6;
const ASK_CREDIT: u16 = 7;
type Ports = (u32, u32); // host, guest

#[derive(Debug, Clone)]
pub struct Mount {
    host: PathBuf,
    guest: String,
    ro: bool,
}
impl FromStr for Mount {
    type Err = anyhow::Error;
    fn from_str(raw: &str) -> Result<Self> {
        let ro = raw.ends_with(":ro");
        let (host, guest) = raw
            .strip_suffix(":ro")
            .unwrap_or(raw)
            .rsplit_once(':')
            .context("expected HOSTDIR:/GUESTPATH[:ro]")?;
        let path = Path::new(guest);
        ensure!(
            !host.is_empty()
                && path.is_absolute()
                && !guest.contains([',', '\0'])
                && !path.components().any(|c| c == Component::ParentDir),
            "invalid mount path"
        );
        let normalized: PathBuf = path.components().collect();
        ensure!(normalized != Path::new("/"), "cannot mount over guest root");
        Ok(Self {
            host: host.into(),
            guest: normalized.to_string_lossy().into_owned(),
            ro,
        })
    }
}
struct Export {
    root: Dir,
    name: String,
    guest: String,
    ro: bool,
}
impl Export {
    fn writable(&self) -> io::Result<()> {
        if self.ro {
            Err(io::ErrorKind::ReadOnlyFilesystem.into())
        } else {
            Ok(())
        }
    }
}
enum Service {
    Files(p9::Server),
    Mount(usize),
    Forward {
        socket: Socket,
        tty_port: Option<u16>,
        opened: bool,
        local_eof: bool,
        remote_eof: bool,
    },
}
struct Connection {
    service: Service,
    connected: bool,
    buf: Vec<u8>,
    out: Vec<u8>,
    sent: u32,
    consumed: u32,
    credit: u32,
    peer_read: u32,
}
impl Connection {
    fn new(service: Service) -> Self {
        Self {
            service,
            connected: false,
            buf: Vec::new(),
            out: Vec::new(),
            sent: 0,
            consumed: 0,
            credit: 0,
            peer_read: 0,
        }
    }
    fn available(&self) -> usize {
        self.credit
            .saturating_sub(self.sent.wrapping_sub(self.peer_read)) as usize
    }
}
#[derive(Clone, Copy)]
enum Destination {
    GuestTcp(u16),
    GuestVsock(u32),
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MountMode {
    Kwtty,
    Kernel,
    GuestRc,
}
pub struct Device {
    mount_mode: MountMode,
    guest: u64,
    ready: bool,
    irq: bool,
    retry_send: bool,
    max: usize,
    exports: Arc<Vec<Export>>,
    pending: VecDeque<usize>,
    mount_active: bool,
    listeners: Vec<(Socket, Destination)>,
    connections: HashMap<Ports, Connection>,
    packets: VecDeque<Vec<u8>>,
    port: u32,
    retry: Instant,
    deadline: Instant,
    next_poll: Instant,
}
impl Device {
    pub fn new(
        mounts: Vec<Mount>,
        forwards: &[(u16, u16)],
        raw: &[(u16, u32)],
        mount_mode: MountMode,
    ) -> Result<Self> {
        let mut exports = Vec::<Export>::new();
        for m in mounts {
            ensure!(
                !exports.iter().any(|e| e.guest == m.guest),
                "duplicate mount {}",
                m.guest
            );
            if mount_mode == MountMode::GuestRc {
                ensure!(
                    m.guest.len() < 1024 && !m.guest.chars().any(char::is_control),
                    "invalid guest mount path {:?}",
                    m.guest
                );
            }
            let root = Dir::open_ambient_dir(&m.host, ambient_authority())
                .with_context(|| format!("open mount {}", m.host.display()))?;
            exports.push(Export {
                root,
                name: format!("fs{}", exports.len()),
                guest: m.guest,
                ro: m.ro,
            });
        }
        let mut listeners = vec![];
        for (host, guest) in forwards
            .iter()
            .map(|&(h, g)| (h, Destination::GuestTcp(g)))
            .chain(raw.iter().map(|&(h, g)| (h, Destination::GuestVsock(g))))
        {
            let l = TcpListener::bind((Ipv4Addr::LOCALHOST, host))
                .with_context(|| format!("bind forwarding listener 127.0.0.1:{host}"))?;
            l.set_nonblocking(true)?;
            listeners.push((l.into(), guest));
        }
        let now = Instant::now();
        Ok(Self {
            guest: 0,
            ready: false,
            irq: false,
            retry_send: false,
            max: 0,
            mount_mode,
            pending: if mount_mode == MountMode::Kernel {
                VecDeque::new()
            } else {
                (0..exports.len()).collect()
            },
            exports: Arc::new(exports),
            listeners,
            mount_active: false,
            connections: HashMap::new(),
            packets: VecDeque::new(),
            port: 49152,
            retry: now,
            deadline: now + Duration::from_secs(120),
            next_poll: now,
        })
    }
    pub fn serve_kwtty(&mut self, listener: UnixListener) -> Result<()> {
        listener.set_nonblocking(true)?;
        self.listeners
            .push((listener.into(), Destination::GuestVsock(1022)));
        Ok(())
    }

    pub fn mount(&self, index: usize) -> Option<(&str, bool)> {
        self.exports.get(index).map(|e| (e.guest.as_str(), e.ro))
    }
    pub fn mount_status(&mut self, status: i32) -> Result<()> {
        let index = (status.unsigned_abs() as usize)
            .checked_sub(1)
            .context("missing mount index")?;
        let export = self.exports.get(index).context("unknown mount index")?;
        ensure!(status > 0, "guest failed to mount {}", export.guest);
        self.pending.retain(|&i| i != index);
        Ok(())
    }
    pub fn init(&mut self, cid: u32, max: u32) -> i32 {
        if cid <= 2 || max <= HEADER as u32 {
            return -22;
        }
        self.guest = cid as u64;
        self.max = (max as usize - HEADER).min(16384);
        0
    }
    // Host PTYs stay with the parent. Reset their guest endpoints in the child
    // and continue allocating ports past those used before the checkpoint.
    pub fn save_console_transport(&self, out: &mut impl Write) -> Result<()> {
        let mut ports: std::collections::BTreeSet<_> = self.connections.keys().copied().collect();
        for packet in &self.packets {
            ports.insert((
                u32::from_le_bytes(packet[16..20].try_into()?),
                u32::from_le_bytes(packet[20..24].try_into()?),
            ));
        }
        out.write_all(b"KTTY")?;
        for value in [
            self.guest as u32,
            self.max as u32,
            self.port,
            u32::from(self.ready),
            ports.len().try_into()?,
        ] {
            out.write_all(&value.to_le_bytes())?;
        }
        for (host, guest) in ports {
            out.write_all(&host.to_le_bytes())?;
            out.write_all(&guest.to_le_bytes())?;
        }
        Ok(())
    }

    pub fn restore_console_transport(&mut self, input: &mut impl Read) -> Result<()> {
        let mut word = || -> Result<u32> {
            let mut bytes = [0; 4];
            input.read_exact(&mut bytes)?;
            Ok(u32::from_le_bytes(bytes))
        };
        self.guest = word()?.into();
        self.max = word()? as usize;
        self.port = word()?;
        self.ready = word()? != 0;
        let count = word()?;
        ensure!(
            count <= 65536 && self.max <= 16384,
            "invalid checkpoint vsock state"
        );
        for _ in 0..count {
            let key = (word()?, word()?);
            self.packet(key, RESET, 0, 0, &[]);
        }
        Ok(())
    }

    pub fn take_irq(&mut self) -> bool {
        std::mem::take(&mut self.irq)
    }
    pub fn rx_len(&mut self) -> usize {
        // kwvsock schedules its first RX work after registering its interrupt.
        self.ready = true;
        self.packets.front().map_or(0, Vec::len)
    }
    pub fn recv(&mut self) -> Option<Vec<u8>> {
        self.irq |= std::mem::take(&mut self.retry_send);
        self.packets.pop_front()
    }
    fn packet(&mut self, key: Ports, op: u16, flags: u32, consumed: u32, data: &[u8]) {
        let mut p = Vec::with_capacity(HEADER + data.len());
        p.extend(2u64.to_le_bytes());
        p.extend(self.guest.to_le_bytes());
        for v in [key.0, key.1, data.len() as u32] {
            p.extend(v.to_le_bytes())
        }
        p.extend(1u16.to_le_bytes());
        p.extend(op.to_le_bytes());
        for v in [flags, WINDOW, consumed] {
            p.extend(v.to_le_bytes())
        }
        p.extend(data);
        self.packets.push_back(p);
        self.irq = true;
    }
    fn dial(&mut self, port: u32, service: Service) {
        let key = (self.port, port);
        self.port = self.port.checked_add(1).unwrap_or(49152);
        self.connections.insert(key, Connection::new(service));
        self.packet(key, REQUEST, 0, 0, &[]);
    }
    fn flush(&mut self, key: Ports, c: &mut Connection) {
        while !c.out.is_empty() && self.packets.len() < 128 {
            let n = c.out.len().min(self.max).min(c.available());
            if n == 0 {
                break;
            }
            self.packet(key, DATA, 0, c.consumed, &c.out[..n]);
            c.sent = c.sent.wrapping_add(n as u32);
            c.out.drain(..n);
        }
    }
    pub fn send(&mut self, h: &[u8; HEADER], data: &[u8]) -> Result<i32> {
        let u32at = |i: usize| u32::from_le_bytes(h[i..i + 4].try_into().unwrap());
        let key = (u32at(20), u32at(16));
        let op = u16::from_le_bytes([h[30], h[31]]);
        if u64::from_le_bytes(h[..8].try_into()?) != self.guest
            || u64::from_le_bytes(h[8..16].try_into()?) != 2
            || h[28..30] != [1, 0]
            || data.len() != u32at(24) as usize
        {
            return Ok(-22);
        }
        if self.packets.len() >= 192 {
            self.retry_send = true;
            return Ok(-11);
        }
        // Guest boot helpers select the export by port and attach with an empty name.
        let export = key
            .0
            .checked_sub(0x5000_0000)
            .map(|i| i as usize)
            .filter(|&i| self.mount_mode == MountMode::GuestRc && i < self.exports.len());
        if op == REQUEST
            && (key.0 == 564 || export.is_some())
            && !self.exports.is_empty()
            && self.connections.len() < 128
            && !self.connections.contains_key(&key)
        {
            let mut c = Connection::new(Service::Files(p9::Server::new(
                self.exports.clone(),
                export,
            )));
            c.connected = true;
            c.credit = u32at(36);
            self.connections.insert(key, c);
            self.packet(key, RESPONSE, 0, 0, &[]);
            return Ok(0);
        }
        let Some(mut c) = self.connections.remove(&key) else {
            if op != RESET {
                self.packet(key, RESET, 0, 0, &[])
            }
            return Ok(0);
        };
        c.credit = u32at(36);
        c.peer_read = u32at(40);
        let keep = match op {
            RESPONSE if !c.connected => {
                c.connected = true;
                c.out = match &c.service {
                    Service::Mount(i) => {
                        let e = &self.exports[*i];
                        let mut args = vec!["/usr/bin/kwbox", "9p", &e.name, &e.guest];
                        if e.ro {
                            args.push("ro")
                        }
                        tty::open(&args, None)?
                    }
                    Service::Forward {
                        tty_port: Some(port),
                        ..
                    } => tty::open(&[], Some(*port))?,
                    _ => vec![],
                };
                true
            }
            DATA if c.connected => {
                if c.buf.len() + data.len() > WINDOW as usize || c.out.len() > 2 * WINDOW as usize {
                    self.packet(key, RESET, 0, 0, &[]);
                    false
                } else {
                    let before = c.buf.len();
                    let result = self.receive_data(&mut c, data);
                    match result {
                        Ok(keep) => {
                            let used = before + data.len() - c.buf.len();
                            c.consumed = c.consumed.wrapping_add(used as u32);
                            if used > 0 {
                                self.packet(key, CREDIT, 0, c.consumed, &[])
                            }
                            if !keep {
                                self.packet(key, SHUTDOWN, 3, c.consumed, &[])
                            }
                            keep
                        }
                        Err(e) if matches!(c.service, Service::Mount(_)) => return Err(e),
                        Err(_) => {
                            self.packet(key, RESET, 0, c.consumed, &[]);
                            false
                        }
                    }
                }
            }
            ASK_CREDIT => {
                self.packet(key, CREDIT, 0, c.consumed, &[]);
                true
            }
            CREDIT => true,
            SHUTDOWN
                if let Service::Forward {
                    remote_eof,
                    local_eof,
                    ..
                } = &mut c.service =>
            {
                let flags = u32at(32);
                if flags & 2 != 0 {
                    *remote_eof = true;
                }
                if flags & 1 != 0 {
                    *local_eof = true;
                    c.out.clear();
                }
                true
            }
            RESET => false,
            _ => {
                self.packet(key, RESET, 0, c.consumed, &[]);
                false
            }
        };
        if keep {
            self.flush(key, &mut c);
            self.connections.insert(key, c);
        } else if let Service::Mount(i) = c.service {
            self.mount_active = false;
            if self.pending.front() == Some(&i) {
                ensure!(
                    !c.connected,
                    "guest closed kwtty before mounting {}",
                    self.exports[i].guest
                );
                self.retry = Instant::now() + Duration::from_millis(200);
            }
        }
        Ok(0)
    }
    fn receive_data(&mut self, c: &mut Connection, data: &[u8]) -> Result<bool> {
        match &mut c.service {
            Service::Files(server) => server.receive(data, &mut c.out)?,
            Service::Mount(i) => {
                c.buf.extend(data);
                while let Some((kind, body)) = tty::frame(&mut c.buf) {
                    match kind {
                        4 => {
                            ensure!(
                                body == [0; 3],
                                "kwtty failed to mount {}",
                                self.exports[*i].guest
                            );
                            self.pending.pop_front();
                            return Ok(false);
                        }
                        5 => bail!(
                            "mount {}: {}",
                            self.exports[*i].guest,
                            String::from_utf8_lossy(&body)
                        ),
                        8 => eprint!("{}", String::from_utf8_lossy(&body)),
                        _ => {}
                    }
                }
            }
            Service::Forward { opened, .. } => {
                c.buf.extend(data);
                if !*opened && let Some((kind, body)) = tty::frame(&mut c.buf) {
                    tty::opened(kind, &body)?;
                    *opened = true;
                }
            }
        }
        Ok(true)
    }
    pub fn poll_interval(&self) -> Option<Duration> {
        if !self.ready {
            return None;
        }
        if !self.listeners.is_empty() {
            Some(Duration::from_millis(10))
        } else if !self.pending.is_empty() {
            Some(Duration::from_millis(100))
        } else {
            None
        }
    }
    pub fn poll(&mut self) -> Result<()> {
        if !self.ready
            || (self.pending.is_empty() && self.listeners.is_empty() && self.connections.is_empty())
        {
            return Ok(());
        }
        let now = Instant::now();
        if !self.pending.is_empty() {
            if self.mount_mode == MountMode::GuestRc {
                ensure!(
                    now < self.deadline,
                    "timed out waiting for the guest to mount {} (check the 9P boot helper on the root disk)",
                    self.exports[self.pending[0]].guest
                );
            } else {
                ensure!(
                    now < self.deadline,
                    "timed out waiting for kwtty to mount {}",
                    self.exports[self.pending[0]].guest
                );
                if !self.mount_active && now >= self.retry {
                    self.dial(1022, Service::Mount(self.pending[0]));
                    self.mount_active = true;
                }
            }
        }
        if now < self.next_poll {
            return Ok(());
        }
        self.next_poll = now + Duration::from_millis(2);
        for i in 0..self.listeners.len() {
            if self.connections.len() >= 128 {
                break;
            }
            match self.listeners[i].0.accept() {
                Ok((socket, _)) => {
                    socket.set_nonblocking(true)?;
                    let (port, tty_port) = match self.listeners[i].1 {
                        Destination::GuestTcp(port) => (1022, Some(port)),
                        Destination::GuestVsock(port) => (port, None),
                    };
                    self.dial(
                        port,
                        Service::Forward {
                            socket,
                            tty_port,
                            opened: tty_port.is_none(),
                            local_eof: false,
                            remote_eof: false,
                        },
                    );
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e.into()),
            }
        }
        if self.connections.is_empty() {
            return Ok(());
        }
        let keys: Vec<_> = self.connections.keys().copied().collect();
        for key in keys {
            if self.packets.len() >= 128 {
                break;
            }
            let mut c = self.connections.remove(&key).unwrap();
            let available = c.available().min(self.max);
            let mut close = false;
            if let Service::Forward {
                socket,
                opened: true,
                local_eof,
                remote_eof,
                ..
            } = &mut c.service
                && c.connected
            {
                if !c.buf.is_empty() {
                    match socket.write(&c.buf) {
                        Ok(n) => {
                            c.buf.drain(..n);
                            c.consumed = c.consumed.wrapping_add(n as u32);
                            self.packet(key, CREDIT, 0, c.consumed, &[])
                        }
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                        _ => close = true,
                    }
                }
                if *remote_eof && c.buf.is_empty() {
                    let _ = socket.shutdown(Shutdown::Write);
                }
                if !*local_eof && available > 0 && c.out.is_empty() {
                    let mut buf = [0; 16384];
                    match socket.read(&mut buf[..available]) {
                        Ok(0) => {
                            *local_eof = true;
                            self.packet(key, SHUTDOWN, 2, c.consumed, &[])
                        }
                        Ok(n) => c.out.extend(&buf[..n]),
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                        _ => close = true,
                    }
                }
                close |= *local_eof && *remote_eof && c.buf.is_empty();
            }
            if close {
                self.packet(key, RESET, 0, c.consumed, &[])
            } else {
                self.flush(key, &mut c);
                self.connections.insert(key, c);
            }
        }
        Ok(())
    }
}
