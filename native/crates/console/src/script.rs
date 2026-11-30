// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use std::{path::PathBuf, time::Duration};

#[derive(Debug)]
pub enum Action {
    Save,
    Text(Vec<u8>),
    Events(Vec<[i32; 4]>),
    Frame(PathBuf),
    Delay(Duration),
}

fn key(code: &str) -> Option<i32> {
    if let Ok(n) = code.parse::<u16>() {
        return Some(n.into());
    }
    if let Some(letter) = code.strip_prefix("Key") {
        for (row, start) in [("QWERTYUIOP", 16), ("ASDFGHJKL", 30), ("ZXCVBNM", 44)] {
            if letter.len() == 1
                && let Some(i) = row.find(letter)
            {
                return Some(start + i as i32);
            }
        }
    }
    Some(match code {
        "Enter" => 28,
        "Escape" => 1,
        "Space" => 57,
        "Tab" => 15,
        "Backspace" => 14,
        "ArrowUp" => 103,
        "ArrowDown" => 108,
        "ArrowLeft" => 105,
        "ArrowRight" => 106,
        "ShiftLeft" => 42,
        "ShiftRight" => 54,
        "ControlLeft" => 29,
        "ControlRight" => 97,
        "AltLeft" => 56,
        "AltRight" => 100,
        _ => return None,
    })
}

fn position(value: &str, extent: u32) -> Option<i32> {
    let f = if let Some(v) = value.strip_suffix('%') {
        v.parse::<f64>().ok()? / 100.
    } else {
        value.parse::<f64>().ok()? / f64::from(extent.saturating_sub(1).max(1))
    };
    if !f.is_finite() {
        return None;
    }
    Some((f.clamp(0., 1.) * 32767.).round() as i32)
}

fn token(raw: &str, display: Option<u32>) -> Option<Action> {
    if let Ok(delay) = super::duration(raw) {
        return Some(Action::Delay(delay));
    }
    if raw == "save" {
        return Some(Action::Save);
    }
    let size = display?;
    let (op, arg) = raw.split_once('=')?;
    let mut events = Vec::new();
    let dev = match op {
        "fb" if !arg.is_empty() => return Some(Action::Frame(arg.into())),
        "key" | "btn" | "abtn" => {
            let (name, pressed) = arg
                .split_once(':')
                .map_or((arg, None), |(n, p)| (n, Some(p)));
            let dev = match op {
                "key" => 0,
                "btn" => 1,
                _ => 2,
            };
            let code = if op == "key" {
                key(name)?
            } else {
                match name {
                    "left" => 272,
                    "right" => 273,
                    "middle" => 274,
                    _ => return None,
                }
            };
            for &value in match pressed {
                Some("0") => &[0][..],
                Some("1") => &[1][..],
                None => &[1, 0][..],
                _ => return None,
            } {
                events.push([dev, 1, code, value]);
                events.push([dev, 0, 0, 0]);
            }
            return Some(Action::Events(events));
        }
        "rel" | "abs" => {
            let (x, y) = arg.split_once(',')?;
            let (dev, typ, x, y) = if op == "rel" {
                (1, 2, x.parse().ok()?, y.parse().ok()?)
            } else {
                (2, 3, position(x, size >> 16)?, position(y, size & 65535)?)
            };
            events.push([dev, typ, 0, x]);
            events.push([dev, typ, 1, y]);
            dev
        }
        "wheel" | "awheel" => {
            let dev = if op == "wheel" { 1 } else { 2 };
            events.push([dev, 2, 8, arg.parse().ok()?]);
            dev
        }
        _ => return None,
    };
    events.push([dev, 0, 0, 0]);
    Some(Action::Events(events))
}

pub fn feed(
    script: String,
    delay: Duration,
    display: Option<u32>,
    mut send: impl FnMut(Action) -> bool + Send + 'static,
) {
    std::thread::spawn(move || {
        std::thread::sleep(delay);
        let text = script.replace("\\n", "\n").replace("^C", "\x03");
        let mut start = 0;
        for (at, _) in text.match_indices('{') {
            if at < start {
                continue;
            }
            let Some(end) = text[at + 1..].find('}') else {
                continue;
            };
            let Some(action) = token(&text[at + 1..at + 1 + end], display) else {
                continue;
            };
            if at > start && !send(Action::Text(text.as_bytes()[start..at].to_vec())) {
                return;
            }
            match action {
                Action::Delay(d) => std::thread::sleep(d),
                other => {
                    if !send(other) {
                        return;
                    }
                }
            }
            start = at + end + 2;
        }
        if start < text.len() {
            send(Action::Text(text.as_bytes()[start..].to_vec()));
        }
    });
}
