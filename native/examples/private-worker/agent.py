#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Run from an Unkernel worker asset directory, with unkernel-native and OpenSSH on PATH."""
import argparse
import fcntl
import getpass
import json
import os
import secrets
import shlex
import shutil
import signal
import socket
import subprocess
import sys
import time
from pathlib import Path
from urllib.parse import urlparse
from urllib.request import Request, urlopen


def available_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--origin", default="https://ssh.tsiry-sandratraina.com")
    parser.add_argument("--state", type=Path, default=Path.home()/".local/state/unkernel-private")
    args = parser.parse_args()
    origin = urlparse(args.origin)
    if origin.scheme != "https" or not origin.hostname or origin.username:
        parser.error("an HTTPS gateway origin is required")
    os.umask(0o077)
    state = args.state.resolve()
    state.mkdir(mode=0o700, parents=True, exist_ok=True)
    lock = (state/"agent.lock").open("a")
    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    key = state/"worker_ed25519"
    if not key.exists():
        subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", key], check=True)
    secret = state/"api-token"
    if not secret.exists():
        secret.write_text(secrets.token_hex(32))
    token = secret.read_text()
    config = state/"registration.json"
    if config.exists() and json.loads(config.read_text())["origin"] != args.origin:
        parser.error("worker is enrolled at another gateway")
    ticket = None if config.exists() else getpass.getpass("Single-use enrollment token: ").strip()
    port, control = available_port(), available_port()
    while port == control:
        control = available_port()
    real_ssh = shutil.which("ssh")
    binary = shutil.which("unkernel-native") or shutil.which("unkernel")
    if not real_ssh or not binary:
        parser.error("install unkernel-native and OpenSSH first")
    shimdir = state/"bin"
    shimdir.mkdir(exist_ok=True)
    shim = shimdir/"ssh"
    shim.write_text("#!/bin/sh\nexec "+shlex.quote(real_ssh)+" -F "+shlex.quote(str(state/"ssh_config"))+' "$@"\n')
    shim.chmod(0o700)
    env = dict(os.environ, UNKERNEL_API_TOKEN=token, UNKERNEL_SSH_TAILNET_BROKER="sandbox-enrollment",
               PATH=str(shimdir)+os.pathsep+os.environ["PATH"])
    api = subprocess.Popen([binary, "serve", "--listen", f"127.0.0.1:{port}", "--database", state/"machines.sqlite3"], env=env)
    tunnel = None
    try:
        for _ in range(100):
            if api.poll() is not None:
                raise RuntimeError("worker API stopped")
            try:
                req = Request(f"http://127.0.0.1:{port}/v1/ssh-node", headers={"Authorization":"Bearer "+token})
                with urlopen(req, timeout=2) as r:
                    identity = json.load(r)["id"]
                break
            except OSError:
                time.sleep(0.2)
        else:
            raise RuntimeError("worker API did not start")
        if not config.exists():
            payload = dict(ticket=ticket, identity=identity, token=token, public_key=key.with_suffix(".pub").read_text().strip())
            req = Request(args.origin+"/v1/workspaces/private-worker/enroll", data=json.dumps(payload).encode(),
                          headers={"Content-Type":"application/json"})
            with urlopen(req, timeout=15) as r:
                registration = dict(json.load(r), origin=args.origin)
            pending = state/"registration.tmp"
            pending.write_text(json.dumps(registration))
            pending.replace(config)
        registration = json.loads(config.read_text())
        known = state/"known_hosts"
        known.write_text("byoc-gateway "+registration["host_key"]+"\n")
        (state/"ssh_config").write_text(
            f'Host sandbox-enrollment\n HostName {origin.hostname}\n Port 22022\n User unkernel-byoc\n'
            f' IdentityFile "{key}"\n UserKnownHostsFile "{known}"\n HostKeyAlias byoc-gateway\n'
            ' IdentitiesOnly yes\n BatchMode yes\n StrictHostKeyChecking yes\n ServerAliveInterval 10\n ServerAliveCountMax 3\n')
        # The control tunnel stays on loopback. Headscale only serves key exchange and Noise here.
        (state/"control-port").write_text(str(control))
        shim.write_text("#!/usr/bin/env python3\n"+f"import sys, os, subprocess, json\nssh={[real_ssh,'-F',str(state/'ssh_config')]!r}+sys.argv[1:]\n"
                       +"if 'sandbox-enrollment' in sys.argv and 'enroll' in sys.argv:\n"
                       +" r=subprocess.run(ssh,stdout=subprocess.PIPE,check=True)\n d=json.loads(r.stdout)\n"
                       +f" d['server']='http://127.0.0.1:{control}'\n print(json.dumps(d))\nelse:\n os.execv(ssh[0],ssh)\n")
        print("Private worker enrolled. Keep this agent running.", flush=True)
        while api.poll() is None:
            tunnel = subprocess.Popen([real_ssh,"-F",state/"ssh_config","-NT","-oExitOnForwardFailure=yes","-R",
                f"127.0.0.1:{registration['port']}:127.0.0.1:{port}","-L",f"127.0.0.1:{control}:127.0.0.1:28448","sandbox-enrollment"])
            while tunnel.poll() is None and api.poll() is None:
                time.sleep(1)
            if api.poll() is None:
                time.sleep(3)
    finally:
        for child in (tunnel, api):
            if child and child.poll() is None:
                child.terminate()
                child.wait()


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
    main()
