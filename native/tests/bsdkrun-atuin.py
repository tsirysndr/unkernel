# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Check Atuin history across cold boots on the bsdkrun worker."""
import argparse
import json
import os
from pathlib import Path
import secrets
import subprocess
import tempfile
import time
from urllib.request import Request, urlopen

RECORD = '''
set -eu
export ATUIN_SESSION="$(atuin uuid)"
id=$(atuin history start -- "$1")
test -n "$id"
atuin history end --exit 0 -- "$id"
atuin history list --cmd-only | grep -Fx "$1"
'''
BIND = 'grep -Eq "^[^ ]+ /root/\\.atuin/data ext4 " /proc/mounts'


def check(args, guest, root):
    executable = root / "bsdkrun"
    executable.symlink_to((args.legacy or args.bsdkrun).resolve())
    db = root / "worker.sqlite"
    state = db.with_suffix(".sqlite.workers") / "bsdkrun"
    token = secrets.token_hex(32)
    env = dict(os.environ, UNKERNEL_BSDKRUN=str(executable), UNKERNEL_API_TOKEN=token,
               BSDKRUN_STATE=str(state))
    env.pop("UNKERNEL_SSH_TAILNET_BROKER", None)
    cmd = [args.unkernel.resolve(), "serve", "--bsdkrun", "--database", db,
           "--listen", "127.0.0.1:0"]
    server = subprocess.Popen(cmd, env=env, stderr=subprocess.PIPE, text=True)
    machine = None
    try:
        line = server.stderr.readline()
        assert line.startswith("Machine API listening on http://127.0.0.1:"), line
        base = line.split()[-1] + "/v1/"

        def api(path, method="GET", body=None):
            headers = {"Authorization": f"Bearer {token}", "Content-Type": "application/json"}
            query = Request(base + path, json.dumps(body).encode() if body else None,
                            headers, method=method)
            with urlopen(query, timeout=20) as response:
                data = response.read()
                return json.loads(data) if data else None

        def wait(predicate):
            deadline = time.monotonic() + 120
            while time.monotonic() < deadline:
                status = api(machine)
                if predicate(status):
                    return
                time.sleep(1)
            raise AssertionError(status)

        owner = secrets.token_hex(32)
        spec = dict(guest=guest, cpus=2, memory_mib=768, daily_seconds=900, network=True)
        machine = "machines/" + api("ssh-machines/" + owner, "PUT", spec)["id"]

        def shell(script, *arguments):
            cli = [executable, "ps", "--json"]
            vms = json.loads(subprocess.check_output(cli, env=env, timeout=10))
            vm, = (vm for vm in vms if vm["name"] == f"uk-{owner}")
            subprocess.run([executable, "exec", vm["id"], "/bin/sh", "-ec", script,
                            "atuin-test", *arguments], env=env, timeout=25, check=True)

        def restart():
            api(machine + "/stop", "POST")
            wait(lambda row: row["state"] == "exited")
            if args.legacy and executable.readlink() == args.legacy.resolve():
                executable.unlink()
                executable.symlink_to(args.bsdkrun.resolve())
            api(machine + "/start", "POST")
            wait(lambda row: row["can_open_shell"])

        wait(lambda row: row["can_open_shell"])
        shell(("! " if args.legacy else "") + BIND)
        shell(RECORD, "echo atuin-before-restart")
        restart()
        lookup = 'export ATUIN_SESSION="$(atuin uuid)"; atuin history list --cmd-only | grep -Fx "$1"'
        for marker in ("echo atuin-after-migration", "echo atuin-after-cold-boot"):
            shell(BIND)
            shell(lookup, "echo atuin-before-restart")
            shell(RECORD, marker)
            if marker == "echo atuin-after-migration":
                restart()
                shell(lookup, marker)
        print(f"{guest}: history persisted across cold boots", flush=True)
    finally:
        try:
            if machine is not None and api(machine)["state"] == "running":
                api(machine + "/stop", "POST")
                wait(lambda row: row["state"] == "exited")
        finally:
            server.terminate()
            server.wait(timeout=25)
            server.stderr.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--unkernel", type=Path, default=Path("target/release/unkernel"))
    parser.add_argument("--bsdkrun", type=Path, required=True)
    parser.add_argument("--legacy", type=Path, help="Bootstrap the first boot with the pre-migration binary")
    parser.add_argument("guest", nargs="+")
    args = parser.parse_args()
    for guest in args.guest:
        with tempfile.TemporaryDirectory(prefix="atuin-vm-") as tmp:
            check(args, guest, Path(tmp))
