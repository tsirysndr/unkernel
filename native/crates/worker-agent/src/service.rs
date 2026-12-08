// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use super::*;
use sha2::{Digest, Sha256};

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}
fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
pub fn install(state: &Path, origin: &str, lock: File) -> Result<()> {
    let name = format!(
        "unkernel-private-{}",
        &hex::encode(Sha256::digest(state.as_os_str().as_encoded_bytes()))[..12]
    );
    let launch = state.join("run-service");
    let exec = env::current_exe()?;
    let mut script = String::from("#!/bin/sh\n");
    for (k, v) in env::vars() {
        if (matches!(k.as_str(), "PATH" | "HOME" | "XDG_CACHE_HOME") || k.starts_with("UNKERNEL_"))
            && k.bytes()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
        {
            script += &format!("export {k}={}\n", quote(&v));
        }
    }
    let state_text = state.to_str().context("non-UTF8 state path")?;
    let launcher = launch.to_str().unwrap();
    ensure!(
        !launcher.chars().any(char::is_control),
        "Unsupported control character in state path"
    );
    script += &format!(
        "exec {} --foreground --state {} --origin {}\n",
        quote(exec.to_str().context("agent path")?),
        quote(state_text),
        quote(origin)
    );
    atomic(&launch, script.as_bytes(), 0o700)?;
    let uid = unsafe { libc::getuid() };
    let account = output(Command::new("id").arg("-un"))?;
    let (dest, content, mode, manager) = if cfg!(target_os = "macos") {
        let label = format!("dev.unkernel.{name}");
        (
            format!("/Library/LaunchDaemons/{label}.plist"),
            format!(
                "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>Label</key><string>{label}</string><key>ProgramArguments</key><array><string>{}</string></array><key>UserName</key><string>{}</string><key>RunAtLoad</key><true/><key>KeepAlive</key><true/><key>ThrottleInterval</key><integer>10</integer></dict></plist>",
                xml(launcher),
                xml(&account)
            ),
            "644",
            "launchd",
        )
    } else if Path::new("/run/systemd/system").is_dir() {
        let path = launcher
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('%', "%%");
        (
            format!("/etc/systemd/system/{name}.service"),
            format!(
                "[Unit]\nDescription=Unkernel private worker\nAfter=network.target\n[Service]\nUser={uid}\nExecStart=:\"{path}\"\nRestart=always\nRestartSec=5\n[Install]\nWantedBy=multi-user.target\n"
            ),
            "644",
            "systemd",
        )
    } else if Path::new("/run/openrc").is_dir() && which("rc-service").is_some() {
        (
            format!("/etc/init.d/{name}"),
            format!(
                "#!/sbin/openrc-run\nsupervisor=supervise-daemon\nworker_launcher={}\ncommand=/bin/sh\ncommand_args='\"$worker_launcher\"'\ncommand_user={uid}\nrespawn_delay=5\nrespawn_max=0\ndepend() {{ need localmount; after net; }}\n",
                quote(launcher)
            ),
            "755",
            "openrc",
        )
    } else {
        bail!("No supported service manager. Use --foreground to run this worker.")
    };
    let mut tmp = tempfile::NamedTempFile::new()?;
    tmp.write_all(content.as_bytes())?;
    tmp.flush()?;
    admin(
        "install",
        &[
            "-o",
            "root",
            "-m",
            mode,
            tmp.path().to_str().unwrap(),
            &dest,
        ],
    )?;
    drop(lock);
    match manager {
        "systemd" => {
            admin("systemctl", &["daemon-reload"])?;
            admin("systemctl", &["enable", "--now", &name])?;
        }
        "openrc" => {
            admin("rc-update", &["add", &name, "default"])?;
            admin("rc-service", &[&name, "start"])?;
        }
        _ => {
            let target = format!("system/dev.unkernel.{name}");
            if Command::new("launchctl")
                .args(["print", &target])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()?
                .success()
            {
                admin("launchctl", &["bootout", &target])?;
            }
            admin("launchctl", &["enable", &target])?;
            admin("launchctl", &["bootstrap", "system", &dest])?;
        }
    }
    println!("Private worker service enabled ({name}).");
    Ok(())
}
