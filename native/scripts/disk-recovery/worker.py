# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Recover owner-scoped bsdkrun attachments after a provider outage."""
import errno
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import time
from urllib.request import Request, urlopen

# Probe through a fresh descriptor on the VM's FUSE disk. A timeout alone
# is ambiguous: only an explicit block I/O or disconnected mount error counts.
def read_disk(path, size):
    try:
        with open(path, "rb", buffering=0) as f:
            if os.fstat(f.fileno()).st_size != size:
                sys.exit(43)
            if len(os.pread(f.fileno(), 4096, 65536)) != 4096:
                sys.exit(1)
    except OSError as error:
        sys.exit(42 if error.errno in (errno.EIO, errno.ENOTCONN) else 1)
    sys.exit(0)

def api(instance, action=None):
    url = cfg["api"] + "/v1/machines/" + instance + ("/" + action if action else "")
    req = Request(url, headers={"Authorization": "Bearer " + env["UNKERNEL_API_TOKEN"]},
                  method="POST" if action else "GET")
    with urlopen(req, timeout=90) as response:
        return json.loads(response.read() or b"{}")

def provider(*args):
    command = ["ssh", "-F", "/dev/null", "-i", str(base / "key"), "-o", "BatchMode=yes",
               "-o", "IdentitiesOnly=yes", "-o", "StrictHostKeyChecking=yes",
               "-o", "UserKnownHostsFile=" + str(base / "hosts"), "-o", "ConnectTimeout=5",
               cfg["host"], *args]
    return json.loads(subprocess.check_output(command, timeout=80))

def release_local_disks(instance):
    # A VM can also have local managed disks. After a clean VM stop, let
    # their manager confirm the provider has exited before releasing them.
    with sqlite3.connect("file:" + cfg["manager_db"] + "?mode=ro", uri=True) as db:
        leases = db.execute("SELECT id,lease FROM volumes WHERE instance=? AND owner=? AND lease IS NOT NULL",
                            (instance, cfg["owner"])).fetchall()
    for disk, token in leases:
        body = dict(owner=cfg["owner"], instance=instance, disk=disk, token=token)
        subprocess.run(["curl", "-fsS", "--max-time", "30", "--unix-socket",
                        str(Path(cfg["manager_db"]).parents[1] / "manager.sock"),
                        "-H", "Content-Type: application/json", "--data-binary", "@-",
                        "http://localhost/volumes/release"],
                       input=json.dumps(body), text=True, check=True, stdout=subprocess.DEVNULL)


def save(path, value):
    tmp = path.with_suffix(".tmp")
    tmp.write_text(json.dumps(value))
    tmp.replace(path)

def recover(disk, instance, size, vm):
    path = base / (disk + ".json")
    mark = json.loads(path.read_text()) if path.exists() else {}
    stage = mark.get("stage")
    state = api(instance)["state"]
    if stage == "starting":
        if state == "running":
            path.unlink()
        elif state == "exited":
            print("Manual boot check required", instance[:12], file=sys.stderr)
        return
    if stage in ("stopping", "released"):
        if state == "running":
            # Another actor started it, or the previous stop was never accepted.
            path.unlink()
            return
        if state != "exited":
            return
        if stage == "stopping":
            provider("release", disk, instance, mark["generation"])
            mark["stage"] = "released"
            save(path, mark)
        release_local_disks(instance)
        mark["stage"] = "starting"
        save(path, mark)
        api(instance, "start")
        print("Restoring VM", instance[:12], flush=True)
        return
    if state != "running" or not vm or not vm["running"]:
        path.unlink(missing_ok=True)
        return
    handles = []
    for fd in Path("/proc", str(vm["pid"]), "fd").iterdir():
        try:
            if os.readlink(fd).startswith("/tmp/bsdkrun-ukdisk-"):
                handles.append(fd)
        except FileNotFoundError:
            continue
    results = [subprocess.run([sys.executable, __file__, "read", str(fd), str(size)],
                              timeout=12).returncode for fd in handles]
    if 0 in results:
        path.unlink(missing_ok=True)
        return
    # Unknown sizes on a disconnected multi-disk VM must not be attributed
    # to this provider if another handle is also unavailable.
    if results.count(42) != 1 or any(code not in (42, 43) for code in results):
        return
    generation = provider("status", disk, instance)["generation"]
    if not generation:
        return
    if mark.get("generation") != generation or mark.get("pid") != vm["pid"]:
        save(path, dict(generation=generation, pid=vm["pid"], since=time.time()))
        return
    if time.time() - mark["since"] < 25:
        return
    if api(instance)["state"] != "running":
        return
    mark["stage"] = "stopping"
    save(path, mark)
    api(instance, "stop")
    print("Stopping VM after repeated disk EIO", instance[:12], flush=True)

if __name__ == "__main__":
    if sys.argv[1] == "read":
        read_disk(sys.argv[2], int(sys.argv[3]))
    base = Path(sys.argv[1]).resolve()
    cfg = json.loads((base / "config.json").read_text())
    os.umask(0o077)
    pid = subprocess.check_output(["systemctl", "--user", "show", "-p", "MainPID",
                                   "--value", cfg["service"]], text=True).strip()
    env = {os.fsdecode(k): os.fsdecode(v) for k, v in
           (p.split(b"=", 1) for p in Path("/proc", pid, "environ").read_bytes().split(b"\0") if p)}
    env["BSDKRUN_STATE"] = cfg["vm_state"]

    with sqlite3.connect("file:" + cfg["manager_db"] + "?mode=ro", uri=True) as db:
        bindings = db.execute("SELECT disk,instance FROM remote_bindings WHERE owner=? AND node=? AND state='attached'",
                              (cfg["owner"], cfg["node"])).fetchall()
    with sqlite3.connect("file:" + cfg["machine_db"] + "?mode=ro", uri=True) as db:
        accounts = dict(db.execute("SELECT public_id,fingerprint FROM ssh_accounts JOIN machine_ids ON row_id=machine_id"))
    vms = {vm["name"]: vm for vm in json.loads(subprocess.check_output(
        [env["UNKERNEL_BSDKRUN"], "ps", "-a", "--json"], env=env, timeout=10))}
    for disk, instance in bindings:
        if disk not in cfg["sizes"] or instance not in accounts:
            continue
        try:
            recover(disk, instance, cfg["sizes"][disk], vms.get("uk-" + accounts[instance]))
        except Exception as error:
            print("Disk recovery deferred", disk[:12], type(error).__name__, file=sys.stderr)
