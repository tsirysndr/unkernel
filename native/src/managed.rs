// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use anyhow::{Context, Result, bail, ensure};
use clap::Args;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use std::io::IsTerminal;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};
use unkernel_console::{Terminal, terminal_size};
use url::Url;

#[derive(Args)]
pub struct Api {
    /// Machine API base URL. Authentication uses UNKERNEL_API_TOKEN.
    #[arg(long, default_value = "http://127.0.0.1:7781")]
    api: String,
}
#[derive(Args)]
pub struct Target {
    /// Machine name, full ID, or unique ID prefix.
    machine: String,
    #[command(flatten)]
    api: Api,
}
#[derive(Deserialize)]
struct Machine {
    id: String,
    name: String,
    state: String,
}

impl Api {
    fn url(&self, suffix: &str) -> Result<Url> {
        let url = Url::parse(&format!(
            "{}/v1/machines{suffix}",
            self.api.trim_end_matches('/')
        ))?;
        ensure!(
            matches!(url.scheme(), "http" | "https"),
            "expected an HTTP(S) API URL"
        );
        Ok(url)
    }
    fn token(&self) -> Result<String> {
        std::env::var("UNKERNEL_API_TOKEN")
            .context("set UNKERNEL_API_TOKEN to the machine API bearer token")
    }
    fn request(&self, suffix: &str, post: bool) -> Result<String> {
        let agent = ureq::Agent::config_builder()
            .max_redirects(0)
            .http_status_as_error(false)
            .build()
            .new_agent();
        let url = self.url(suffix)?;
        let auth = format!("Bearer {}", self.token()?);
        let mut response = if post {
            agent
                .post(url.as_str())
                .header("Authorization", auth)
                .send_empty()?
        } else {
            agent
                .get(url.as_str())
                .header("Authorization", auth)
                .call()?
        };
        let status = response.status();
        let body = response.body_mut().read_to_string()?;
        ensure!(status.is_success(), "machine API returned {status}: {body}");
        Ok(body)
    }
    fn machines(&self) -> Result<Vec<Machine>> {
        Ok(serde_json::from_str(&self.request("", false)?)?)
    }
    pub fn list(&self, running: bool) -> Result<()> {
        let machines = self.machines()?;
        println!("ID\tNAME\tSTATE");
        for m in machines.iter().filter(|m| !running || m.state == "running") {
            let short_id = m.id.get(..12).context("invalid machine ID from server")?;
            println!("{short_id}\t{}\t{}", m.name, m.state);
        }
        Ok(())
    }
}
impl Target {
    fn id(&self) -> Result<&str> {
        validate_selector(&self.machine)?;
        Ok(&self.machine)
    }
    pub fn action(&self, action: &str) -> Result<()> {
        let m: Machine = serde_json::from_str(
            &self
                .api
                .request(&format!("/{}/{action}", self.id()?), true)?,
        )?;
        println!("{}\t{}", m.name, m.state);
        Ok(())
    }
    pub async fn shell(&self) -> Result<()> {
        let size = terminal_size().unwrap_or(24 << 16 | 80);
        let mut url = self.api.url(&format!("/{}/terminals", self.id()?))?;
        url.set_scheme(if url.scheme() == "https" { "wss" } else { "ws" })
            .unwrap();
        url.set_query(Some(&format!("rows={}&cols={}", size >> 16, size & 65535)));
        let mut req = url.as_str().into_client_request()?;
        req.headers_mut().insert(
            "Authorization",
            format!("Bearer {}", self.api.token()?).parse()?,
        );
        let (ws, _) = tokio_tungstenite::connect_async(req).await?;
        let (mut sink, mut stream) = ws.split();
        let _raw = Terminal::enter()?;
        let mut winch =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::window_change())?;
        let mut stdin = tokio::io::stdin();
        let mut stdout = tokio::io::stdout();
        let mut buf = [0; 8192];
        let mut eof = false;
        let interactive = std::io::stdin().is_terminal();
        loop {
            tokio::select! {
                input = stdin.read(&mut buf), if !eof => {
                    let n = input?;
                    if n == 0 {
                        eof = true;
                        if !interactive { sink.send(Message::Binary(vec![4].into())).await?; }
                        continue;
                    }
                    let detach = interactive.then(|| buf[..n].iter().position(|&c| c == 0x1d)).flatten();
                    let end = detach.unwrap_or(n);
                    if end > 0 {
                        sink.send(Message::Binary(buf[..end].to_vec().into())).await?;
                    }
                    if detach.is_some() {
                        sink.close().await?;
                        return Ok(());
                    }
                }
                _ = winch.recv() => {
                    if let Some(size) = terminal_size() {
                        let dimensions = serde_json::json!({"rows":size >> 16, "cols":size & 65535});
                        sink.send(Message::Text(dimensions.to_string().into())).await?;
                    }
                }
                message = stream.next() => match message.transpose()? {
                    Some(Message::Binary(bytes)) => {
                        stdout.write_all(&bytes).await?;
                        stdout.flush().await?;
                    }
                    Some(Message::Text(err)) => bail!("{err}"),
                    Some(Message::Close(_)) | None => return Ok(()),
                    _ => {}
                }
            }
        }
    }
}

pub fn validate_selector(selector: &str) -> Result<()> {
    ensure!(
        !selector.is_empty()
            && selector
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_'),
        "expected a machine name or ID"
    );
    Ok(())
}
