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

fn welcome_copy(html: bool) -> String {
    let heading = |text: &str, level| {
        if html {
            format!(r#"<strong role="heading" aria-level="{level}"># {text}</strong>"#)
        } else {
            format!("# {text}")
        }
    };
    let command = |value: &str| {
        if html {
            format!(
                r#"<code class="accent">{value}</code><button type="button" class="copy" aria-label="Copy {value}" title="Copy to clipboard"><svg viewBox="0 0 20 20" aria-hidden="true"><g><rect x="7" y="7" width="10" height="10" rx="1"/><path d="M5 13H3V3h10v2"/></g><path class="check" d="m3 10 4 4 10-10"/></svg></button>"#
            )
        } else {
            value.to_owned()
        }
    };
    let link = |label: &str, url: &str| {
        if html {
            format!(r#"<a href="{url}" target="_blank" rel="noopener">{label}</a>"#)
        } else {
            format!("{label} ({url})")
        }
    };
    format!(
        r#"{welcome}

Open a terminal and run this command to get your own free Alpine Linux sandbox. No signup required.

{alpine}

Your first connection starts the sandbox. Boot messages may appear while you wait for the login prompt. To come back later, run the same command with the same SSH key.

These sandboxes run real kernels compiled to WebAssembly. Learn more about {unkernel}.

{ssh}
Want a different operating system? Use its name as the SSH username. For example, to start Debian, run {debian}.

- Linux: alpine, debian, nixos, ubuntu, fedora, alma, rocky, arch, gentoo, opensuse, slackware
- BSD: freebsd, netbsd, openbsd
- Zircon: zircon
- Debian with a tool preinstalled: codex, claude, opencode, kiro, hermes, openclaw

{rex_heading}
Prefer a terminal app? Supported sandboxes come with {rex} preinstalled.

In the app, choose ‘Add Host’ and paste this address to open a Debian sandbox.

{rex_address}

Select the same SSH key you use in your terminal, then open the sandbox terminal. For Alpine, replace debian with alpine. OpenBSD and NetBSD use SSH only.

{dashboard}
To manage your sandboxes in a browser, run this command with the SSH key you used to create them.

{ui}

Open the private link it prints within 10 minutes. The link works once. From the dashboard, you can see your sandboxes, start or stop them, restart them, or open a terminal in your browser.

{byoc}
Bring your own compute. Turn a 64-bit Linux or macOS machine into a private worker for your sandboxes. Only your SSH key’s workspace can place sandboxes on it.

Run this command on the machine you want to use as a worker.

{install_worker}

When the agent asks for a token, open ‘Private workers’ in your dashboard, name the worker, and choose ‘Get enrollment token’. Paste the token into the worker terminal. The installer sets up a background service so the worker reconnects after a reboot.

Under ‘Place a new sandbox’, select your worker and an operating system. Then connect over SSH with your usual key.

{network}
Sandboxes you create with the same SSH key automatically share a private network, even on different workers. Each SSH key has its own network. No Tailscale account or setup is needed.

To try it, expand a running sandbox’s hostname in the dashboard and copy its ping command. Run it in another sandbox created with the same key. You can also ping the private IP shown there.

Need a hand or have an idea? {discord}."#,
        welcome = heading("Welcome to Unkernel Sandbox", 1),
        alpine = command("ssh ssh.tsiry-sandratraina.com"),
        unkernel = link("Unkernel", "https://unkernel.dev"),
        ssh = heading("SSH", 2),
        debian = command("ssh debian@ssh.tsiry-sandratraina.com"),
        rex_heading = heading("Rex", 2),
        rex = link("Superlogical Rex", "https://www.superlogical.com/rex"),
        rex_address = command("ssh://debian@ssh.tsiry-sandratraina.com"),
        dashboard = heading("Dashboard", 2),
        ui = command("ssh ui@ssh.tsiry-sandratraina.com"),
        byoc = heading("BYOC", 2),
        install_worker = command("curl -fsSL https://ssh.tsiry-sandratraina.com/agent.sh | sh"),
        network = heading("Private networking", 2),
        discord = link("Join us on Discord", "https://discord.gg/4rekw95cNX"),
    )
}

fn allocation_summary(sample: &str, now: u64) -> Option<String> {
    let fields = sample
        .split_whitespace()
        .map(str::parse::<u64>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    let (at, workers, guests, cpus, memory, reporting, complete) = match fields.as_slice() {
        [at, workers, guests, cpus, memory] => {
            (*at, *workers, *guests, *cpus, *memory, *workers, true)
        }
        [at, workers, guests, cpus, memory, reporting] => (
            *at,
            *workers,
            *guests,
            *cpus,
            *memory,
            *reporting,
            workers == reporting,
        ),
        [
            at,
            workers,
            guests,
            cpus,
            memory,
            reporting,
            complete @ 0..=1,
        ] => (
            *at,
            *workers,
            *guests,
            *cpus,
            *memory,
            *reporting,
            *complete == 1,
        ),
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
    if !complete && guests == 0 {
        return Some(format!("{coverage} · allocations unknown"));
    }
    let lower = if complete { "" } else { "≥" };
    Some(format!(
        "{coverage} · {lower}{guests} active guests · {lower}{cpus} vCPUs allocated · {lower}{:.1} GiB RAM allocated",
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
    let message = welcome_copy(html);
    let body = if html {
        Html(format!(r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>Unkernel Sandbox</title>
<link rel="manifest" href="/app.webmanifest"><meta name="theme-color" content='#080b0d'>
<link rel="apple-touch-icon" href="/pwa/icon-180.png">
<link rel="stylesheet" href="/welcome.css?v=space-mono"></head>
<body><nav class="top"><div class="try-group"><a class="try" href="/try/?try=1" target="_blank" rel="noopener" title="Open a Debian sandbox in a new tab: it runs in your browser and is reachable by ssh">Try in a new tab</a><button type="button" class="try-more" aria-haspopup="menu" aria-expanded="false" aria-controls="try-menu" title="Choose a distro">&#9662;</button>
<ul id="try-menu" class="try-menu" role="menu" hidden>
<li role="none"><a role="menuitem" href="/try/?try=1&amp;distro=debian" target="_blank" rel="noopener">Debian</a></li>
<li role="none"><a role="menuitem" data-distro="nixos" aria-disabled="true" target="_blank" rel="noopener">NixOS</a></li>
<li role="none"><a role="menuitem" data-distro="alpine" aria-disabled="true" target="_blank" rel="noopener">Alpine</a></li>
<li role="none"><a role="menuitem" data-distro="fedora" aria-disabled="true" target="_blank" rel="noopener">Fedora</a></li>
<li role="none"><a role="menuitem" data-distro="slackware" aria-disabled="true" target="_blank" rel="noopener">Slackware</a></li>
<li role="none"><a role="menuitem" data-distro="gentoo" aria-disabled="true" target="_blank" rel="noopener">Gentoo</a></li>
<li role="none"><a role="menuitem" data-distro="arch" aria-disabled="true" target="_blank" rel="noopener">Arch</a></li>
<li role="none"><a role="menuitem" data-distro="freebsd" aria-disabled="true" target="_blank" rel="noopener">FreeBSD</a></li>
<li role="none"><a role="menuitem" data-distro="openbsd" aria-disabled="true" target="_blank" rel="noopener">OpenBSD</a></li>
<li role="none"><a role="menuitem" data-distro="netbsd" aria-disabled="true" target="_blank" rel="noopener">NetBSD</a></li>
<li role="none"><a role="menuitem" data-distro="ubuntu" aria-disabled="true" target="_blank" rel="noopener">Ubuntu</a></li>
</ul></div></nav><main><pre><span class="accent">{LOGO}</span>

{message}</pre></main>
<footer aria-label="Public cluster allocations"><strong class="mode">CLUSTER</strong><span id="stats">{summary}</span></footer>
<span class="sr-status" role="status" id="copy-status"></span>
<script>
{{
  // The distro menu of the Try button: its arrow opens it; a click elsewhere or Escape closes it.
  const more = document.querySelector("button.try-more"), menu = document.getElementById("try-menu");
  const syncWindowColor = () => {{
    document.querySelector('meta[name="theme-color"]').content = getComputedStyle(document.documentElement).backgroundColor;
  }};
  syncWindowColor();
  window.addEventListener("pageshow", syncWindowColor);
  const standalone = matchMedia("(display-mode: standalone)");
  function updateTryLinks() {{
    const inApp = standalone.matches || navigator.standalone === true;
    const primary = document.querySelector("a.try");
    primary.textContent = inApp ? "Try a sandbox" : "Try in a new tab";
    primary.title = inApp ? "Open a Debian sandbox" : "Open a Debian sandbox in a new tab";
    for (const link of [primary, ...menu.querySelectorAll("a")]) {{
      link.target = inApp ? "_self" : "_blank";
    }}
  }}
  document.querySelector(".try-group").addEventListener("click", (event) => {{
    const link = event.target.closest("a[href]");
    if (!link || link.target !== "_self" || event.defaultPrevented || event.button !== 0 ||
        event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    // A standalone launch replaces the welcome screen in the app's history.
    event.preventDefault();
    location.replace(link.href);
  }});
  updateTryLinks();
  standalone.addEventListener("change", updateTryLinks);
  if ("serviceWorker" in navigator) {{
    navigator.serviceWorker.register("/welcome-sw.js").catch(console.warn);
  }}
  const enabled = () => [...menu.querySelectorAll("a[href]")];
  const show = (on) => {{ menu.hidden = !on; more.setAttribute("aria-expanded", String(on)); }};
  const sync = async () => {{
    try {{
      const response = await fetch("/try/guests.json", {{ cache: "no-cache" }});
      if (!response.ok) return;
      const guests = await response.json();
      for (const item of menu.querySelectorAll("[data-distro]")) {{
        const distro = item.dataset.distro;
        if (Object.hasOwn(guests, distro)) {{
          item.href = "/try/?try=1&distro=" + encodeURIComponent(distro);
          item.removeAttribute("aria-disabled");
        }} else {{
          item.removeAttribute("href");
          item.setAttribute("aria-disabled", "true");
        }}
      }}
    }} catch {{ /* Keep the last known menu if the manifest is unavailable. */ }}
  }};
  more.addEventListener("click", (e) => {{
    e.stopPropagation();
    show(menu.hidden);
    if (!menu.hidden) {{ enabled()[0]?.focus(); void sync(); }}
  }});
  more.addEventListener("keydown", (e) => {{
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault();
    show(true);
    enabled().at(e.key === "ArrowDown" ? 0 : -1)?.focus();
    void sync();
  }});
  document.addEventListener("click", (e) => {{ if (!menu.hidden && !menu.contains(e.target)) show(false); }});
  document.addEventListener("keydown", (e) => {{ if (e.key === "Escape" && !menu.hidden) {{ show(false); more.focus(); }} }});
  menu.addEventListener("click", (e) => {{ if (e.target.closest("a[href]")) {{ show(false); more.focus(); }} }});
  menu.addEventListener("keydown", (e) => {{
    const items = enabled(), current = items.indexOf(document.activeElement);
    const next = e.key === "ArrowDown" ? (current + 1) % items.length
      : e.key === "ArrowUp" ? (current + items.length - 1) % items.length
      : e.key === "Home" ? 0 : e.key === "End" ? items.length - 1 : null;
    if (next !== null) {{ e.preventDefault(); items[next]?.focus(); }}
  }});
}}
document.querySelectorAll("button.copy").forEach(button => {{
  let timer;
  button.addEventListener("click", async () => {{
    const status = document.getElementById("copy-status");
    try {{
      await navigator.clipboard.writeText(button.previousElementSibling.textContent);
      button.classList.add("copied");
      status.textContent = "Copied to clipboard";
      clearTimeout(timer);
      timer = setTimeout(() => button.classList.remove("copied"), 1500);
    }} catch {{
      const range = document.createRange();
      range.selectNodeContents(button.previousElementSibling);
      const selection = window.getSelection();
      selection.removeAllRanges();
      selection.addRange(range);
      status.textContent = "Clipboard unavailable. Use the copy shortcut to copy the selected text.";
      window.alert(status.textContent);
    }}
  }});
}});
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
        format!("{LOGO}\n\n{message}\n\nCLUSTER  {summary}\n").into_response()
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

fn font(bytes: &'static [u8]) -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "font/woff2"),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        bytes,
    )
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::io::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:8088").await?;
    let app = Router::new()
        .route("/", get(welcome))
        .route("/app.webmanifest", get(|| async {
            ([(header::CONTENT_TYPE, "application/manifest+json")], include_str!("../pwa/app.webmanifest"))
        }))
        .route("/welcome-sw.js", get(|| async {
            ([(header::CONTENT_TYPE, "text/javascript"), (header::CACHE_CONTROL, "no-cache")], include_str!("../pwa/sw.js"))
        }))
        .route("/pwa/icon-180.png", get(|| async {
            ([(header::CONTENT_TYPE, "image/png")], include_bytes!("../pwa/icon-180.png").as_slice())
        }))
        .route("/pwa/icon-192.png", get(|| async {
            ([(header::CONTENT_TYPE, "image/png")], include_bytes!("../pwa/icon-192.png").as_slice())
        }))
        .route("/pwa/icon-512.png", get(|| async {
            ([(header::CONTENT_TYPE, "image/png")], include_bytes!("../pwa/icon-512.png").as_slice())
        }))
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
            get(|| async { font(include_bytes!("../fonts/Iosevka-Regular.woff2")) }),
        )
        .route(
            "/fonts/SpaceMono-Regular.woff2",
            get(|| async { font(include_bytes!("../fonts/SpaceMono-Regular.woff2")) }),
        )
        .route(
            "/fonts/SpaceMono-Bold.woff2",
            get(|| async { font(include_bytes!("../fonts/SpaceMono-Bold.woff2")) }),
        )
        .route(
            "/fonts/SpaceMono-OFL.txt",
            get(|| async { include_str!("../fonts/SpaceMono-OFL.txt") }),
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
                "2/3 workers reporting · ≥7 active guests · ≥28 vCPUs allocated · ≥6.0 GiB RAM allocated"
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
        assert_eq!(
            allocation_summary("100 4 17 56 8704 4 1", 150).as_deref(),
            Some("4 workers · 17 active guests · 56 vCPUs allocated · 8.5 GiB RAM allocated")
        );
        assert_eq!(
            allocation_summary("100 4 0 0 0 4 0", 150).as_deref(),
            Some("4 workers · allocations unknown")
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
