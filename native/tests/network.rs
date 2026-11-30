// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use std::{
    fs,
    io::{BufRead, BufReader},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::Duration,
};

// Exercise the lifetime pipe independently of networking software installed
// on the test host. The stand-in publishes its PID in the private directory.
fn supervisor(bin: &Path) -> (Child, PathBuf, rustix::process::Pid) {
    let paths = std::env::join_paths(
        std::iter::once(bin.to_owned())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_unkernel-native"))
        .args(["network-helper", "gvproxy"])
        .env("PATH", paths)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let path = BufReader::new(child.stdout.take().unwrap())
        .lines()
        .next()
        .unwrap()
        .unwrap();
    let dir = Path::new(&path).parent().unwrap().to_owned();
    for _ in 0..200 {
        if let Ok(text) = fs::read_to_string(dir.join("pid"))
            && let Ok(raw) = text.trim().parse()
        {
            return (child, dir, rustix::process::Pid::from_raw(raw).unwrap());
        }
        thread::sleep(Duration::from_millis(10));
    }
    drop(child.stdin.take());
    let _ = child.wait();
    panic!("backend did not start");
}

#[test]
fn loss_of_owner_reaps_only_its_backend() {
    let bin = tempfile::tempdir().unwrap();
    let mock = bin.path().join("gvproxy");
    fs::write(
        &mock,
        "#!/bin/sh\necho $$ > \"${2%/*}/pid\"\nexec sleep 60\n",
    )
    .unwrap();
    fs::set_permissions(mock, fs::Permissions::from_mode(0o700)).unwrap();
    let (mut first, a, pid_a) = supervisor(bin.path());
    let (mut second, b, pid_b) = supervisor(bin.path());
    assert_ne!(a, b);
    drop(first.stdin.take());
    assert!(first.wait().unwrap().success());
    assert!(!a.exists());
    assert_eq!(
        rustix::process::test_kill_process(pid_a),
        Err(rustix::io::Errno::SRCH)
    );
    rustix::process::test_kill_process(pid_b).unwrap();
    assert!(b.exists());
    drop(second.stdin.take());
    assert!(second.wait().unwrap().success());
    assert!(!b.exists());
    assert_eq!(
        rustix::process::test_kill_process(pid_b),
        Err(rustix::io::Errno::SRCH)
    );
}
