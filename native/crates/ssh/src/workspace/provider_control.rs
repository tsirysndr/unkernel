// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use super::{Api, Code, Value, json, wire};
use prost::Message;
use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

pub(super) const ADVERTISE: &str = "x-unkernel-disk-control";
pub(super) const VERSION: &str = "protobuf-v1";

fn endpoints() -> &'static Mutex<HashSet<String>> {
    static CACHE: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

pub(super) fn remember(endpoint: String, supported: bool) {
    let mut cache = endpoints().lock().unwrap();
    if supported {
        if cache.len() >= 256 && !cache.contains(&endpoint) {
            cache.clear();
        }
        cache.insert(endpoint);
    } else {
        cache.remove(&endpoint);
    }
}

pub(super) fn encode(endpoint: &str, body: &Value) -> Option<Vec<u8>> {
    if body["action"] != "peer" || !endpoints().lock().unwrap().contains(endpoint) {
        return None;
    }
    let op = body["op"].as_str()?;
    let string = |field: &str| body[field].as_str().unwrap_or_default().to_owned();
    let mut request = wire::ProviderControlRequest {
        owner: string("owner"),
        disk: string("disk"),
        instance: string("instance"),
        bind: string("bind"),
        ..Default::default()
    };
    if op == "relay" {
        request.relay = Some(wire::provider_control_request::Relay {
            lease: string("lease"),
            url: string("url"),
            ticket: string("ticket"),
        });
    } else {
        let operation = wire::control_request::Operation::from_str_name(&op.to_ascii_uppercase())?;
        request.control = Some(wire::ControlRequest {
            operation: operation.into(),
            stream: u32::from(body["stream"] == 1),
            lease: string("lease"),
        });
    }
    Some(request.encode_to_vec())
}

pub(super) fn decode(bytes: &[u8], op: &Value) -> Api<Value> {
    let response = wire::ControlResponse::decode(bytes).map_err(|_| Code::BAD_GATEWAY)?;
    match (op.as_str(), response.opened) {
        (Some("open"), Some(v)) => Ok(json!({
            "lease":v.lease, "size":v.size, "stream":v.stream,
            "direct":v.direct.map(|d| json!({"host":d.host,"port":d.port,"ticket":d.ticket}))
        })),
        (Some("open"), None) | (_, Some(_)) => Err(Code::BAD_GATEWAY),
        (_, None) => Ok(Value::Null),
    }
}
