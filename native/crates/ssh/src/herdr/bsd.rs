// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use super::{Backend, Operation, terminal};
use anyhow::{Context, Result, bail, ensure};
use futures_util::{SinkExt, StreamExt};
use russh::{Channel, ChannelMsg, server::Msg};
use std::time::Duration;
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

pub(super) async fn serve(
    channel: &mut Channel<Msg>,
    worker: &Backend,
    id: &str,
    op: Operation,
) -> Result<u32> {
    let args = match op {
        Operation::Connect(Some(session)) => format!("connect {session}"),
        Operation::Connect(None) => "connect".into(),
        Operation::Locate => "locate".into(),
        Operation::Version => "version".into(),
        Operation::Platform => "platform".into(),
    };
    let mut url = worker.api.join(&format!("/v1/machines/{id}/terminals"))?;
    url.set_scheme(if url.scheme() == "https" { "wss" } else { "ws" })
        .unwrap();
    let mut request = url.as_str().into_client_request()?;
    request
        .headers_mut()
        .insert("Authorization", format!("Bearer {}", worker.token).parse()?);
    let (mut ws, mut pending) = tokio::time::timeout(Duration::from_secs(180), async {
        let (mut ws, _) = connect_async(request).await?;
        let command = format!("exec /bin/sh -c 'stty -echo; echo UKMON_SCRIPT; stty raw -echo || exit 1; printf \"\\036HC_BOOT\\037\"; exec perl - {args}'\r");
        terminal::login_command(&mut ws, "unkernel", &command, b"\x1eHC_BOOT\x1f").await?;
        ws.send(Message::Binary(include_bytes!("bridge.pl").as_slice().into())).await?;
        const READY: &[u8] = b"\x1eHC_READY\x1f";
        let mut buf = Vec::new();
        loop {
            match ws.next().await.transpose()? {
                Some(Message::Binary(bytes)) => buf.extend_from_slice(&bytes),
                Some(Message::Ping(_) | Message::Pong(_)) => continue,
                _ => bail!("BSD guest closed the Herdr bootstrap"),
            }
            if let Some(i) = buf.windows(READY.len()).position(|w| w == READY) {
                return Ok::<_,anyhow::Error>((ws,buf.split_off(i+READY.len())));
            }
            ensure!(buf.len()<8192,"BSD guest failed to start the Herdr bridge");
        }
    }).await.context("BSD guest login timed out")??;
    let mut eof = false;
    loop {
        while pending.len() >= 5 {
            let len = u32::from_be_bytes(pending[1..5].try_into()?) as usize;
            ensure!(len <= 16384, "invalid BSD Herdr frame length");
            if pending.len() < 5 + len {
                break;
            }
            let data = &pending[5..5 + len];
            match pending[0] {
                0 => channel.data_bytes(data.to_vec()).await?,
                1 => channel.extended_data_bytes(1, data.to_vec()).await?,
                2 => return Ok(u32::from_be_bytes(data.try_into()?)),
                _ => bail!("invalid BSD Herdr frame"),
            }
            pending.drain(..5 + len);
        }
        tokio::select! {
            message=ws.next()=>match message.transpose()? {
                Some(Message::Binary(bytes)) => pending.extend_from_slice(&bytes),
                Some(Message::Ping(_) | Message::Pong(_)) => {},
                _ => bail!("BSD Herdr stream closed before exit"),
            },
            message=channel.wait()=>match message {
                Some(ChannelMsg::Data{data}) if !eof => for chunk in data.chunks(65536) {
                    let mut frame=Vec::with_capacity(4+chunk.len());
                    frame.extend_from_slice(&(chunk.len() as u32).to_be_bytes());
                    frame.extend_from_slice(chunk);
                    ws.send(Message::Binary(frame.into())).await?;
                },
                Some(ChannelMsg::Eof) if !eof => { eof=true; ws.send(Message::Binary(vec![0;4].into())).await?; },
                Some(ChannelMsg::Close) | None => return Ok(0),
                _=>{},
            }
        }
    }
}
