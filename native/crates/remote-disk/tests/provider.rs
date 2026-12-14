// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
use tokio::net::TcpListener;
use unkernel_remote_disk::{Backend, Client, serve};

struct Pattern(Arc<AtomicUsize>);
impl Backend for Pattern {
    fn size(&self) -> u64 {
        4096
    }
    fn writable(&self) -> bool {
        true
    }
    async fn read(&self, offset: u64, mut buf: Vec<u8>) -> io::Result<Vec<u8>> {
        for (i, b) in buf.iter_mut().enumerate() {
            *b = (offset + i as u64) as u8;
        }
        Ok(buf)
    }
    async fn write(&self, _: u64, _: Vec<u8>) -> io::Result<Vec<u8>> {
        Err(io::Error::other("test backend failure"))
    }
    async fn flush(&self) -> io::Result<()> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn backend_failure_preserves_framing_and_flush_order() -> io::Result<()> {
    let listen = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listen.local_addr()?.to_string();
    let flushes = Arc::new(AtomicUsize::new(0));
    tokio::spawn(serve(listen, Pattern(flushes.clone())));
    tokio::task::spawn_blocking(move || {
        let client = Client::connect(&addr, true)?;
        assert!(client.write(0, &[1]).is_err());
        assert!(client.read(u64::MAX, &mut [0; 1]).is_err());
        let mut data = [0; 3];
        client.read(255, &mut data)?;
        assert_eq!(data, [255, 0, 1]);
        client.flush()?;
        assert_eq!(flushes.load(Ordering::SeqCst), 1);
        Ok(())
    })
    .await?
}

#[cfg(feature = "webtransport")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn authenticated_quic_attach() -> Result<(), Box<dyn std::error::Error>> {
    use unkernel_remote_disk::webtransport;
    use wtransport::{ClientConfig, Endpoint, Identity, ServerConfig};
    let id = Identity::self_signed(["localhost", "127.0.0.1"])?;
    let hash = id.certificate_chain().as_slice()[0].hash();
    let endpoint = Endpoint::server(
        ServerConfig::builder()
            .with_bind_address("127.0.0.1:0".parse()?)
            .with_identity(id)
            .build(),
    )?;
    let url = format!("https://{}/disk", endpoint.local_addr()?);
    let token = "private-token-for-the-test-disk-only";
    tokio::spawn(webtransport::serve(
        endpoint,
        Pattern(Default::default()),
        token,
    ));
    for (key, accepted) in [
        ("incorrect-token-for-the-test-disk-only", false),
        (token, true),
    ] {
        let listen = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listen.local_addr()?.to_string();
        let config = ClientConfig::builder()
            .with_bind_default()
            .with_server_certificate_hashes([hash.clone()])
            .build();
        let relay = tokio::spawn(webtransport::bridge(listen, config, url.clone(), key));
        tokio::task::spawn_blocking(move || -> io::Result<()> {
            let result = Client::connect(&addr, false);
            if accepted {
                let mut data = [0; 3];
                result?.read(19, &mut data)?;
                assert_eq!(data, [19, 20, 21]);
            } else {
                assert!(result.is_err());
            }
            Ok(())
        })
        .await??;
        relay.abort();
    }
    Ok(())
}

#[test]
fn interrupted_read_detaches_the_client() -> io::Result<()> {
    use std::io::{Read, Write};
    let listen = std::net::TcpListener::bind("127.0.0.1:0")?;
    let addr = listen.local_addr()?.to_string();
    let peer = std::thread::spawn(move || -> io::Result<()> {
        let (mut stream, _) = listen.accept()?;
        stream.read_exact(&mut [0; 9])?;
        stream.write_all(b"UKDISK01")?;
        stream.write_all(&[0])?;
        stream.write_all(&4096u64.to_be_bytes())?;
        stream.read_exact(&mut [0; 13])?;
        stream.write_all(&[0, 42])
    });
    let client = Client::connect(&addr, false)?;
    assert!(client.read(0, &mut [0; 32]).is_err());
    assert_eq!(
        client.read(0, &mut [0; 1]).unwrap_err().kind(),
        io::ErrorKind::NotConnected
    );
    peer.join().unwrap()
}
