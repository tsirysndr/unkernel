#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Exercise isolated volume assignment, writer fencing and reattachment on a real guest."""
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from urllib.error import HTTPError
from urllib.request import Request, urlopen
import json
import os
import secrets
import tempfile
import time

from ssh import ROOT, port, process, ready


def main():
    filesystem = os.environ.get("UNKERNEL_TEST_VOLUME_FS", "raw")
    assert filesystem in ("raw", "btrfs", "zfs")
    profile = os.environ.get("UNKERNEL_TEST_VOLUME_GUEST", "alpine")
    with tempfile.TemporaryDirectory() as directory:
        api = port()
        token = secrets.token_hex(32)
        env = {**os.environ, "UNKERNEL_API_TOKEN": token, "UNKERNEL_WORKERD_DIR": directory,
               "UNKERNEL_WORKERD_VOLUME_PROVIDER": str(ROOT / "target/release/unkernel-remote-disk"),
               "UNKERNEL_WORKERD_CPUS": "1", "UNKERNEL_WORKERD_SLOTS": "2"}
        def call(path, body=None, method=None):
            req = Request(f"http://127.0.0.1:{api}" + path, data=json.dumps(body).encode() if body is not None else None,
                          method=method, headers={"Authorization": "Bearer " + token})
            with urlopen(req, timeout=120) as response:
                return json.loads(response.read() or "null")

        owner, stranger, disk = [secrets.token_hex(32) for _ in range(3)]
        def volume(action, **kwargs):
            return call("/v1/workspace-disks", {"action": action, "owner": owner, "disk": disk, **kwargs})

        def guest_io(target, write=False, another=False):
            path = "/v1/machines/" + target["instance"]
            call(path + "/start", {})
            for _ in range(240):
                with urlopen(Request(f"http://127.0.0.1:{api}{path}/logs",
                                     headers={"Authorization": "Bearer " + token}), timeout=5) as response:
                    if b"/dev/hvc0" in response.read():
                        break
                time.sleep(.25)
            cmd = "sudo head -c 12 /dev/wdc"
            if write:
                cmd = "printf volume-probe | sudo dd of=/dev/wdc conv=fsync,notrunc && " + cmd
            if filesystem != "raw":
                directory = "/data/uk_" + disk
                # Check the mount before writing. A file in the root overlay
                # would otherwise produce a false positive on same-guest tests.
                wait = f"for i in $(seq 1 60); do mount | grep -Fq ' on {directory} ' && break; sleep 1; done; "
                cmd = wait + f"mount | grep -Fq ' on {directory} ' && "
                if write:
                    cmd += f"printf volume-probe | sudo tee {directory}/proof >/dev/null && sync && "
                cmd += f"sudo cat {directory}/proof"
            if another:
                cmd = 'test "$(cat /sys/block/wdd/size)" = 4194304 && ' + cmd
            result = call(path + "/exec", {"command": "/bin/sh", "args": ["-c", cmd], "timeout_ms": 90000})
            assert result["exit_code"] == 0 and result["stdout"] == "volume-probe", result
            call(path + "/stop", {})

        with process([ROOT / "native/examples/workerd/serve.sh", f"--socket-addr=api=127.0.0.1:{api}"], env=env) as worker:
            ready(api, worker)
            guests = []
            for _ in range(2):
                key = secrets.token_hex(32)
                m = call("/v1/ssh-machines/" + key, {"guest": profile, "cpus": 1, "memory_mib": 512, "daily_seconds": 900}, "PUT")
                call("/v1/machines/" + m["id"] + "/stop", {})
                guests.append({"instance": m["id"], "key": key})
            volume("create" if filesystem == "raw" else "create-formatted", filesystem=filesystem, name="test", gib=1)
            assert volume("list", owner=stranger) == []
            try:
                volume("attach", owner=stranger, **guests[0])
            except HTTPError as e:
                assert e.code == 404
            else:
                raise AssertionError("another owner attached the disk")
            def attach(target):
                try:
                    volume("attach", **target)
                    return True
                except HTTPError as e:
                    assert e.code == 409
                    return False
            with ThreadPoolExecutor(2) as pool:
                winners = list(pool.map(attach, guests))
            assert sum(winners) == 1
            first, second = guests[winners.index(True)], guests[winners.index(False)]
            other_disk = secrets.token_hex(32)
            volume("create", disk=other_disk, name="second", gib=2)
            volume("attach", disk=other_disk, **first)
            guest_io(first, True, another=True)
            volume("detach", disk=other_disk, **first)
            volume("delete", disk=other_disk)
            volume("detach", **first)
            volume("attach", **second)
            guest_io(second)
            call("/v1/machines/" + second["instance"], method="DELETE")
            assert volume("list")[0]["state"] == "available"
            volume("delete")
            assert volume("list") == []
            print("PASS: owner isolation, concurrent attachment, guest write, clean detach, second guest read and independent disk lifetime")


if __name__ == "__main__":
    main()
