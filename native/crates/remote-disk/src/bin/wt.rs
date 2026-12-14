// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use std::{env, error::Error, time::Duration};
use tokio::net::TcpListener;
use unkernel_remote_disk::{FileBackend, webtransport};
use wtransport::{ClientConfig, Endpoint, Identity, ServerConfig, tls};

async fn client_config() -> Result<ClientConfig, Box<dyn Error>> {
    let builder = ClientConfig::builder().with_bind_default();
    let transport = if let Some(path) = env::var_os("UKDISK_CA_PEM") {
        let cert = tls::Certificate::load_pemfile(path).await?;
        let mut roots = tls::rustls::RootCertStore::empty();
        roots.add(cert.der().into())?;
        builder.with_custom_tls(tls::client::build_default_tls_config(roots.into(), None))
    } else {
        builder.with_native_certs()
    };
    Ok(transport
        .keep_alive_interval(Some(Duration::from_secs(5)))
        .build())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    const USAGE: &str = "usage: unkernel-disk-wt serve IP:PORT IMAGE CERT.pem KEY.pem [--write] | bridge LOOPBACK:PORT https://HOST:PORT/disk";
    let args: Vec<_> = env::args().skip(1).collect();
    let token = env::var("UKDISK_TOKEN")?;
    match args.as_slice() {
        [cmd, addr, url] if cmd == "bridge" => {
            let listener = TcpListener::bind(addr).await?;
            webtransport::bridge(listener, client_config().await?, url.clone(), &token).await?;
        }
        [cmd, addr, image, cert, key, flags @ ..]
            if cmd == "serve" && (flags.is_empty() || flags == ["--write"]) =>
        {
            let identity = Identity::load_pemfiles(cert, key).await?;
            let config = ServerConfig::builder()
                .with_bind_address(addr.parse()?)
                .with_identity(identity)
                .build();
            let disk = FileBackend::open(image, !flags.is_empty())?;
            webtransport::serve(Endpoint::server(config)?, disk, &token).await?;
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}
