// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
mod bsd;

use super::{Backend, Connection, terminal};
use anyhow::{Context, Result, anyhow, ensure};
use futures_util::{SinkExt, StreamExt};
use russh::{Channel, ChannelMsg, server::Msg};
use std::{sync::Arc, time::Duration};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Error, Message, client::IntoClientRequest},
};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Operation {
    Connect(Option<String>),
    Version,
    Locate,
    Platform,
}

impl Operation {
    pub(super) fn parse(command: &[u8]) -> Option<Self> {
        let command = std::str::from_utf8(command).ok()?;
        const PREFIX: &str = r#"sh -c 'p=$(command -v herdr-core) || p=$HOME/.local/bin/herdr-core; [ -x "$p" ] || { echo "herdr-core is not installed here" >&2; exit 127; }; "#;
        const SUFFIX: &str = r#"exec "$p" connect'"#;
        if let Some(session) = command
            .strip_prefix(PREFIX)
            .and_then(|s| s.strip_suffix(SUFFIX))
        {
            return if session.is_empty() {
                Some(Self::Connect(None))
            } else {
                parse_session(session.strip_prefix("HC_SESSION=")?.strip_suffix(' ')?)
            };
        }
        match command {
            "uname -sm" => return Some(Self::Platform),
            "command -v herdr-core" | "command -v hc" => return Some(Self::Locate),
            _ => {}
        }
        let (binary, arguments) = command.split_once(' ')?;
        if !matches!(
            binary,
            "hc" | "herdr-core" | "/usr/local/bin/hc" | "/usr/local/bin/herdr-core"
        ) {
            return None;
        }
        match arguments {
            "connect" => Some(Self::Connect(None)),
            "--version" => Some(Self::Version),
            value => parse_session(value.strip_prefix("connect --session ")?),
        }
    }
}

fn parse_session(session: &str) -> Option<Operation> {
    (session.len() <= 32
        && session
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && session
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b)))
    .then(|| Operation::Connect(Some(session.to_owned())))
}

pub(super) fn supported(backend: &Backend) -> bool {
    backend.quota["guest"]
        .as_str()
        .is_some_and(|os| !matches!(os, "xnu" | "zircon"))
}

pub(super) async fn serve(
    channel: &mut Channel<Msg>,
    backend: Arc<Backend>,
    key: &str,
    public_key: &str,
    trace: &Connection,
    operation: Operation,
) -> Result<u32> {
    let bsd = matches!(backend.quota["guest"].as_str(), Some("freebsd" | "netbsd" | "openbsd"));
    let (worker, _, id) =
        terminal::claim_guest(backend, key, public_key, trace, None, true).await?;
    if bsd { return bsd::serve(channel, &worker, &id, operation).await; }
    let mut url = worker.api.join(&format!("/v1/machines/{id}/herdr"))?;
    url.set_scheme(if url.scheme() == "https" { "wss" } else { "ws" })
        .map_err(|_| anyhow!("invalid worker address"))?;
    {
        let mut query = url.query_pairs_mut();
        match operation {
            Operation::Connect(session) => {
                query.append_pair("op", "connect");
                if let Some(session) = session {
                    query.append_pair("session", &session);
                }
            }
            Operation::Version => {
                query.append_pair("op", "version");
            }
            Operation::Locate => {
                query.append_pair("op", "locate");
            }
            Operation::Platform => {
                query.append_pair("op", "platform");
            }
        }
    }
    let authorization: tokio_tungstenite::tungstenite::http::HeaderValue =
        format!("Bearer {}", worker.token).parse()?;
    let dial = async {
        loop {
            let mut request = url.as_str().into_client_request()?;
            request.headers_mut().insert("Authorization", authorization.clone());
            match tokio::time::timeout(Duration::from_secs(15), connect_async(request))
                .await
                .context("Herdr worker connection timed out")?
            {
                Ok((socket, _)) => return Ok::<_, anyhow::Error>(socket),
                Err(Error::Http(response)) if response.status().as_u16() == 409 => {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
                Err(error) => return Err(error).context("Herdr is unavailable on this worker"),
            }
        }
    };
    let mut socket = tokio::time::timeout(Duration::from_secs(120), dial)
        .await
        .context("Guest did not become ready for Herdr within 120 seconds")??;
    let mut sent_eof = false;
    loop {
        tokio::select! {
            message = channel.wait() => match message {
                Some(ChannelMsg::Data { data }) if !sent_eof => socket.send(Message::Binary(data)).await?,
                Some(ChannelMsg::Eof) if !sent_eof => {
                    socket.send(Message::Text("eof".into())).await?;
                    sent_eof = true;
                }
                Some(ChannelMsg::Close) | None => return Ok(0),
                _ => {}
            },
            message = socket.next() => match message.transpose()? {
                Some(Message::Binary(data)) => {
                    ensure!(!data.is_empty(), "empty Herdr worker frame");
                    match data[0] {
                        0 => channel.data_bytes(data.slice(1..)).await?,
                        1 => channel.extended_data_bytes(1, data.slice(1..)).await?,
                        _ => return Err(anyhow!("invalid Herdr worker frame")),
                    }
                }
                Some(Message::Text(text)) => {
                    return text.strip_prefix("exit:").and_then(|code| code.parse().ok())
                        .context("invalid Herdr worker exit status");
                }
                Some(Message::Close(_)) | None => return Err(anyhow!("Herdr guest connection closed")),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Operation;

    #[test]
    fn recognizes_only_fixed_guest_operations() {
        assert_eq!(
            Operation::parse(b"hc connect"),
            Some(Operation::Connect(None))
        );
        assert_eq!(
            Operation::parse(b"herdr-core connect --session work-1"),
            Some(Operation::Connect(Some("work-1".into())))
        );
        let upstream = r#"sh -c 'p=$(command -v herdr-core) || p=$HOME/.local/bin/herdr-core; [ -x "$p" ] || { echo "herdr-core is not installed here" >&2; exit 127; }; HC_SESSION=work-1 exec "$p" connect'"#;
        assert_eq!(
            Operation::parse(upstream.as_bytes()),
            Some(Operation::Connect(Some("work-1".into())))
        );
        assert!(Operation::parse(upstream.replace("work-1", "x;id").as_bytes()).is_none());
        assert!(Operation::parse(b"hc connect; id").is_none());
        assert!(Operation::parse(b"sudo herdr-core connect").is_none());
    }
}
