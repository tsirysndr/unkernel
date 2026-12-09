// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use crate::{App, monitor, store::Log};
use axum::{
    Extension,
    extract::{Query, State},
    response::{
        IntoResponse,
        sse::{Event, KeepAlive, Sse},
    },
};
use base64::{Engine, engine::general_purpose::STANDARD};
use futures_util::{
    StreamExt,
    stream::{self, BoxStream},
};
use serde::Deserialize;
use std::{convert::Infallible, sync::Arc};
use tokio::sync::watch;

pub(crate) type Inventory = watch::Sender<Option<Arc<String>>>;
type Events = BoxStream<'static, Result<Event, Infallible>>;

fn watch_events<T: Clone + Send + Sync + 'static>(
    mut rx: watch::Receiver<T>,
    event: impl Fn(&T) -> Option<Event> + Send + Sync + 'static,
) -> Events {
    rx.mark_changed();
    stream::unfold((rx, event), |(mut rx, event)| async move {
        loop {
            rx.changed().await.ok()?;
            let next = event(&rx.borrow_and_update());
            if let Some(next) = next {
                return Some((Ok(next), (rx, event)));
            }
        }
    })
    .boxed()
}
#[derive(Deserialize, Default)]
pub(crate) struct Topics {
    logs: Option<String>,
    monitor: Option<String>,
    run: Option<u64>,
    offset: Option<u64>,
}
fn log_events(
    log: Log,
    mut change: watch::Receiver<()>,
    run: Option<u64>,
    offset: Option<u64>,
) -> Events {
    change.mark_changed();
    stream::unfold(
        (log, change, run, offset),
        |(log, mut change, mut run, mut offset)| async move {
            loop {
                change.changed().await.ok()?;
                let event = {
                    let output = log.lock().unwrap();
                    let (start, bytes) = output.read_since(run, offset);
                    let changed =
                        run != Some(output.run) || offset != Some(start) || !bytes.is_empty();
                    run = Some(output.run);
                    offset = Some(output.end);
                    changed.then(|| {
                        let data = serde_json::json!({
                            "run": output.run.to_string(),
                            "start": start,
                            "bytes": STANDARD.encode(bytes)
                        });
                        Event::default().event("logs").data(data.to_string())
                    })
                };
                if let Some(event) = event {
                    return Some((Ok(event), (log, change, run, offset)));
                }
            }
        },
    )
    .boxed()
}
pub(crate) async fn open(
    State(app): State<App>,
    Extension(inventory): Extension<Inventory>,
    Query(topics): Query<Topics>,
) -> impl IntoResponse {
    let mut streams = vec![watch_events(inventory.subscribe(), |json| {
        json.as_ref()
            .map(|j| Event::default().event("machines").data(j.as_str()))
    })];
    let mut store = app.lock().await;
    if let Some(m) = topics
        .logs
        .and_then(|s| store.resolve(&s).ok())
        .and_then(|id| store.machines.get(&id))
    {
        streams.push(log_events(
            m.log.clone(),
            m.log_changed.subscribe(),
            topics.run,
            topics.offset,
        ));
    }
    let bsdkrun = store.bsdkrun;
    if let Some(m) = topics
        .monitor
        .and_then(|s| store.resolve(&s).ok())
        .and_then(|id| store.machines.get_mut(&id))
        && let Some(live) = m.live.as_mut()
    {
        let rx = monitor::subscribe(live, m.status.metadata.as_ref().and_then(|v| v.os), bsdkrun);
        streams.push(watch_events(rx, |s| {
            s.as_ref()
                .map(|(_, v)| Event::default().event("monitor").data(v.as_str()))
        }));
    }
    (
        [("x-accel-buffering", "no")],
        Sse::new(stream::select_all(streams)).keep_alive(KeepAlive::default()),
    )
}
