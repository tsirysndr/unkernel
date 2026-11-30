// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use anyhow::{Result, anyhow, ensure};
use std::io::IsTerminal;
use std::{io, time::Duration};

pub fn duration(text: &str) -> Result<Duration> {
    Ok(Duration::try_from_secs_f64(text.parse()?)?)
}

pub fn size(text: &str) -> Result<u32> {
    let (cols, rows) = text
        .split_once('x')
        .ok_or_else(|| anyhow!("expected COLSxROWS"))?;
    let cols = cols.parse::<u16>()?;
    let rows = rows.parse::<u16>()?;
    ensure!(
        cols != 0 && rows != 0,
        "terminal dimensions must be positive"
    );
    Ok(u32::from(rows) << 16 | u32::from(cols))
}

pub fn terminal_size() -> Option<u32> {
    let size = rustix::termios::tcgetwinsize(io::stdout()).ok()?;
    (size.ws_col != 0 && size.ws_row != 0)
        .then_some(u32::from(size.ws_row) << 16 | u32::from(size.ws_col))
}

pub fn feed(
    script: String,
    delay: Duration,
    mut send: impl FnMut(Vec<u8>) -> bool + Send + 'static,
) {
    std::thread::spawn(move || {
        std::thread::sleep(delay);
        let text = script.replace("\\n", "\n").replace("^C", "\x03");
        let mut start = 0;
        for (at, _) in text.match_indices('{') {
            let Some(end) = text[at + 1..].find('}') else {
                continue;
            };
            let token = &text[at + 1..at + 1 + end];
            if !token.is_empty()
                && token.bytes().all(|b| b.is_ascii_digit() || b == b'.')
                && let Ok(delay) = duration(token)
            {
                if at > start && !send(text.as_bytes()[start..at].to_vec()) {
                    return;
                }
                std::thread::sleep(delay);
                start = at + end + 2;
            }
        }
        if start < text.len() {
            let _ = send(text.as_bytes()[start..].to_vec());
        }
    });
}
pub struct Terminal(Option<rustix::termios::Termios>);
impl Terminal {
    pub fn enter() -> Result<Self> {
        use rustix::termios::*;
        if !io::stdin().is_terminal() {
            return Ok(Self(None));
        }
        let old = tcgetattr(io::stdin())?;
        let mut raw = old.clone();
        raw.make_raw();
        tcsetattr(io::stdin(), OptionalActions::Now, &raw)?;
        Ok(Self(Some(old)))
    }
}
impl Drop for Terminal {
    fn drop(&mut self) {
        if let Some(t) = &self.0 {
            let _ =
                rustix::termios::tcsetattr(io::stdin(), rustix::termios::OptionalActions::Now, t);
        }
    }
}
