// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use axum::{
    Router,
    http::{HeaderMap, header},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use tokio::net::TcpListener;

const LOGO: &str = r#"              __
   __________/ /_
  / ___/ ___/ __ \
 (__  |__  ) / / /
/____/____/_/ /_/"#;

const MESSAGE: &str = r#"Welcome to unkernel sandbox! These free SSH sandboxes run real Linux and BSD kernels compiled to WebAssembly.
Try a shell script, compare commands across operating systems, compile a small program, or explore tools like ps and sysctl.
Reconnect with the same SSH key and OS to return to your guest.

"#;

const SSH_COMMAND: &str = "ssh alpine@ssh.tsiry-sandratraina.com";
const NIXOS_COMMAND: &str = "ssh nixos@ssh.tsiry-sandratraina.com";
const GUESTS: &str = r#"Choose alpine, debian, nixos, freebsd, netbsd, or openbsd as the SSH username.

"#;

const DISCORD: &str = "https://discord.gg/4rekw95cNX";
const INVITE: &str = "Share feedback and request features on";

async fn welcome(headers: HeaderMap) -> Response {
    let html = headers.get_all(header::ACCEPT).iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|range| {
            let mut parts = range.split(';').map(str::trim);
            parts.next().is_some_and(|mime| mime.eq_ignore_ascii_case("text/html"))
                && parts.all(|param| !matches!(param.split_once('='), Some(("q", q)) if q.trim().parse::<f32>().unwrap_or(0.0) <= 0.0))
        });

    let body = if html {
        Html(format!(r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>unkernel SSH</title>
<style>
@font-face {{ font-family: Iosevka; src: url("/fonts/Iosevka-Regular.woff2") format("woff2"); font-weight: 400; font-style: normal; font-display: swap }}
:root {{ --accent: #00ffd7; color-scheme: dark; background: #080b0d; color: #dee2e4 }}
body {{ margin: 0; padding: clamp(1rem, 4vw, 3rem); font: 1rem/1.55 Iosevka, ui-monospace, "SFMono-Regular", Consolas, monospace }}
pre {{ margin: 0; max-width: 84ch; font: inherit; white-space: pre-wrap; overflow-wrap: anywhere }}
.accent, a, a:visited {{ color: var(--accent) }}
a {{ text-decoration: underline; text-underline-offset: .18em }}
::selection {{ background: var(--accent); color: #080b0d }}
a:focus-visible {{ outline: 2px solid currentColor; outline-offset: 3px }}
</style></head>
<body><pre><span class="accent">{LOGO}</span>

{MESSAGE}Connect with <span class="accent">{SSH_COMMAND}</span>
For NixOS, use <span class="accent">{NIXOS_COMMAND}</span>
{GUESTS}{INVITE} <a href="{DISCORD}">Discord</a>.</pre></body></html>"#)).into_response()
    } else {
        format!(
            "{LOGO}\n\n{MESSAGE}Connect with {SSH_COMMAND}\nFor NixOS, use {NIXOS_COMMAND}\n{GUESTS}{INVITE} Discord at {DISCORD}\n"
        )
        .into_response()
    };
    ([(header::VARY, "Accept")], body).into_response()
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::io::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:8088").await?;
    let app = Router::new()
        .route("/", get(welcome))
        .route(
            "/fonts/Iosevka-Regular.woff2",
            get(|| async {
                (
                    [
                        (header::CONTENT_TYPE, "font/woff2"),
                        (header::CACHE_CONTROL, "public, max-age=86400"),
                    ],
                    include_bytes!("../fonts/Iosevka-Regular.woff2").as_slice(),
                )
            }),
        )
        .route(
            "/fonts/OFL.txt",
            get(|| async { include_str!("../fonts/OFL.txt") }),
        );
    axum::serve(listener, app).await
}
