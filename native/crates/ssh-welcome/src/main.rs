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

const MESSAGE: &str = r#"Welcome to Unkernel Sandbox! Free, instant SSH sandboxes running real Linux and BSD kernels compiled to WebAssembly, with Superlogical Rex preinstalled. No signup, no setup, no configuration.
Reconnect with the same SSH key and OS to return to your guest.

"#;

const SSH_COMMAND: &str = "ssh alpine@ssh.tsiry-sandratraina.com";
const NIXOS_COMMAND: &str = "ssh nixos@ssh.tsiry-sandratraina.com";
const GUESTS: &str = r#"Choose alpine, debian, nixos, ubuntu, fedora, alma, rocky, arch, gentoo, opensuse, slackware, freebsd, netbsd, openbsd, or zircon as the SSH username.
For Debian with a preinstalled tool, use codex, claude, opencode, kiro, hermes, or openclaw.

"#;

const DASHBOARD_COMMAND: &str = "ssh ui@ssh.tsiry-sandratraina.com";
const DASHBOARD_HELP: &str = "Open the private, single-use link in your browser within 10 minutes. From the dashboard you can start, stop, or restart guests associated with that SSH key and open their terminals.";

const DISCORD: &str = "https://discord.gg/4rekw95cNX";
const INVITE: &str = "Share feedback and request features on";

fn allocation_summary(sample: &str, now: u64) -> Option<String> {
    let fields = sample
        .split_whitespace()
        .map(str::parse::<u64>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    let (at, workers, guests, cpus, memory, reporting) = match fields.as_slice() {
        [at, workers, guests, cpus, memory] => (*at, *workers, *guests, *cpus, *memory, *workers),
        [at, workers, guests, cpus, memory, reporting] => {
            (*at, *workers, *guests, *cpus, *memory, *reporting)
        }
        _ => return None,
    };
    if now.checked_sub(at)? > 90 || workers == 0 || reporting > workers {
        return None;
    }
    if reporting == 0 {
        return Some(format!(
            "0/{workers} workers reporting · allocations unknown"
        ));
    }
    let coverage = if reporting == workers {
        format!("{workers} workers")
    } else {
        format!("{reporting}/{workers} workers reporting")
    };
    Some(format!(
        "{coverage} · {guests} active guests · {cpus} vCPUs allocated · {:.1} GiB RAM allocated",
        memory as f64 / 1024.0
    ))
}

async fn status() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let sample = tokio::fs::read_to_string("/run/unkernel-public-status/allocations")
        .await
        .unwrap_or_default();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    allocation_summary(&sample, now)
        .unwrap_or_else(|| "Resource totals temporarily unavailable".into())
}

async fn welcome(headers: HeaderMap) -> Response {
    let html = headers.get_all(header::ACCEPT).iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|range| {
            let mut parts = range.split(';').map(str::trim);
            parts.next().is_some_and(|mime| mime.eq_ignore_ascii_case("text/html"))
                && parts.all(|param| !matches!(param.split_once('='), Some(("q", q)) if q.trim().parse::<f32>().unwrap_or(0.0) <= 0.0))
        });

    let summary = status().await;
    let rex_url = "https://www.superlogical.com/rex";
    let body = if html {
        let rex = format!(r#"<a href="{rex_url}" target="_blank" rel="noopener">Rex</a>"#);
        let message = MESSAGE
            .replacen("Unkernel", r#"<a href="https://unkernel.dev" target="_blank" rel="noopener">Unkernel</a>"#, 1)
            .replace("Rex", &rex);
        Html(format!(r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>unkernel SSH</title>
<link rel="stylesheet" href="/welcome.css"></head>
<body><main><pre><span class="accent">{LOGO}</span>

{message}<strong role="heading" aria-level="2"># SSH</strong>
Connect with <span class="accent">{SSH_COMMAND}</span>
For NixOS, use <span class="accent">{NIXOS_COMMAND}</span>
{GUESTS}<strong role="heading" aria-level="2"># Rex</strong>
In {rex}, choose 'Add Host' and enter <code class="accent">ssh://alpine@ssh.tsiry-sandratraina.com</code>.
Connect with your SSH key, then open the guest terminal.
For Debian, use <code class="accent">ssh://debian@ssh.tsiry-sandratraina.com</code>. Use the same key on return visits.

<strong role="heading" aria-level="2"># Dashboard</strong>
Run <code class="accent">{DASHBOARD_COMMAND}</code> with the SSH key you use for your guests.
{DASHBOARD_HELP}

{INVITE} <a href="{DISCORD}">Discord</a>.</pre></main>
<footer aria-label="Public cluster allocations"><strong class="mode">CLUSTER</strong><span id="stats">{summary}</span></footer>
<script>
const stats = document.getElementById("stats");
function render(summary) {{
  const parts = summary.trim().split(" · ");
  if (parts.length !== 4) {{ stats.textContent = summary.trim(); return; }}
  const labels = [parts[0].includes("/") ? "reporting" : "workers", "guests", "vCPU", "GiB"];
  stats.replaceChildren(...parts.map((part, i) => {{
    const segment = document.createElement("span");
    segment.className = "stat";
    segment.title = part;
    segment.setAttribute("aria-label", part);
    const value = document.createElement("b");
    value.textContent = part.split(" ")[0];
    segment.append(value, " " + labels[i]);
    return segment;
  }}));
}}
render(stats.textContent);
setInterval(async () => {{
  try {{
    const response = await fetch("/status", {{cache:"no-store"}});
    if (!response.ok) throw Error();
    render(await response.text());
  }} catch {{ render("Resource totals temporarily unavailable"); }}
}}, 30000);
</script></body></html>"#)).into_response()
    } else {
        format!(
            "{LOGO}\n\n{MESSAGE}Connect with {SSH_COMMAND}\nFor NixOS, use {NIXOS_COMMAND}\n{GUESTS}Superlogical Rex: {rex_url}\n\n# Dashboard\nRun {DASHBOARD_COMMAND} with the SSH key you use for your guests.\n{DASHBOARD_HELP}\n\n{INVITE} Discord at {DISCORD}\n\nCLUSTER  {summary}\n"
        )
        .into_response()
    };
    (
        [
            (header::VARY, "Accept"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body,
    )
        .into_response()
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::io::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:8088").await?;
    let app = Router::new()
        .route("/", get(welcome))
        .route(
            "/welcome.css",
            get(|| async {
                (
                    [
                        (header::CONTENT_TYPE, "text/css; charset=utf-8"),
                        (header::CACHE_CONTROL, "no-cache"),
                    ],
                    include_str!("welcome.css"),
                )
            }),
        )
        .route(
            "/status",
            get(|| async { ([(header::CACHE_CONTROL, "no-store")], status().await) }),
        )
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

#[cfg(test)]
mod tests {
    use super::allocation_summary;

    #[test]
    fn public_totals_require_a_fresh_numeric_sample() {
        assert_eq!(
            allocation_summary("100 3 8 28 7680", 190).as_deref(),
            Some("3 workers · 8 active guests · 28 vCPUs allocated · 7.5 GiB RAM allocated"),
        );
        assert_eq!(
            allocation_summary("100 3 7 28 6144 2", 150).as_deref(),
            Some(
                "2/3 workers reporting · 7 active guests · 28 vCPUs allocated · 6.0 GiB RAM allocated"
            )
        );
        assert_eq!(
            allocation_summary("100 3 0 0 0 0", 150).as_deref(),
            Some("0/3 workers reporting · allocations unknown")
        );
        assert_eq!(
            allocation_summary("100 3 8 28 7680 3", 150),
            allocation_summary("100 3 8 28 7680", 150)
        );
        for sample in [
            "99 3 8 28 7680",
            "100 3 0 0 0 4",
            "191 3 8 28 7680",
            "",
            "100 1 2",
            "100 1 2 3 private",
            "100 1 2 3 4 extra",
        ] {
            assert!(allocation_summary(sample, 190).is_none());
        }
    }
}
