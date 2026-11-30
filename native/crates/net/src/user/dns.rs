// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use hickory_proto::{
    op::{Message, MessageType, OpCode, ResponseCode},
    rr::{RData, Record, RecordType, rdata::A},
};
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr},
};

// Wisp resolves destinations at the relay. Keep assigned names stable for
// the session, including the lifetime of established guest connections.
#[derive(Default)]
pub struct Names {
    by_name: HashMap<String, Ipv4Addr>,
    by_ip: HashMap<Ipv4Addr, String>,
}
impl Names {
    pub fn target(&self, ip: IpAddr) -> String {
        if let IpAddr::V4(addr) = ip
            && let Some(name) = self.by_ip.get(&addr)
        {
            return name.clone();
        }
        ip.to_string()
    }
    pub fn reply(&mut self, query: &[u8]) -> Option<Vec<u8>> {
        let request = Message::from_vec(query).ok()?;
        if request.message_type() != MessageType::Query || request.queries().len() != 1 {
            return None;
        }
        let q = &request.queries()[0];
        let mut response = Message::new();
        response
            .set_id(request.id())
            .set_message_type(MessageType::Response)
            .set_recursion_desired(request.recursion_desired())
            .set_recursion_available(true)
            .add_query(q.clone());
        if request.op_code() != OpCode::Query {
            response.set_response_code(ResponseCode::NotImp);
        } else if q.query_type() == RecordType::A {
            let name = q
                .name()
                .to_ascii()
                .trim_end_matches('.')
                .to_ascii_lowercase();
            let addr = if let Some(addr) = self.by_name.get(&name) {
                Some(*addr)
            } else if self.by_ip.len() < 131070 {
                let addr = Ipv4Addr::from(
                    u32::from(Ipv4Addr::new(198, 18, 0, 1)) + self.by_ip.len() as u32,
                );
                self.by_ip.insert(addr, name.clone());
                self.by_name.insert(name, addr);
                Some(addr)
            } else {
                None
            };
            if let Some(addr) = addr {
                response.add_answer(Record::from_rdata(q.name().clone(), 60, RData::A(A(addr))));
            } else {
                response.set_response_code(ResponseCode::ServFail);
            }
        }
        response.to_vec().ok()
    }
}

pub async fn serve_tcp(
    guest: &mut netstack_smoltcp::TcpStream,
    names: std::sync::Arc<std::sync::Mutex<Names>>,
) -> anyhow::Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    loop {
        let mut query =
            vec![0; usize::from(tokio::time::timeout(super::IDLE, guest.read_u16()).await??)];
        tokio::time::timeout(super::IDLE, guest.read_exact(&mut query)).await??;
        let Some(reply) = names.lock().unwrap().reply(&query) else {
            return Ok(());
        };
        guest.write_u16(u16::try_from(reply.len())?).await?;
        guest.write_all(&reply).await?;
    }
}
