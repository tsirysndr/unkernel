#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Boot from a Rust export, attach a raw volume and verify a cold readback."""
import hashlib
import json
import os
import secrets
import tempfile
import time
from contextlib import ExitStack
from pathlib import Path
from urllib.request import Request, urlopen

from ssh import ROOT, port, process, ready


def main():
    provider = ROOT / "target/release/unkernel-remote-disk"
    image = ROOT / "vendor/build/distro/alpine.erofs"
    with tempfile.TemporaryDirectory() as directory, ExitStack() as services:
        temp = Path(directory)
        images = temp / "images"
        images.mkdir()
        raw = temp / "volume.raw"
        with raw.open("wb") as disk:
            disk.truncate(4 * 1024 * 1024)

        def export(path, *flags):
            number = port()
            address = f"127.0.0.1:{number}"
            proc = services.enter_context(process([provider, path, "--listen", address, *flags]))
            ready(number, proc)
            return "ukdisk://" + address

        config = temp / "remote.json"
        settings = {"images": {"alpine": {"uri": export(image),
                    "digest": hashlib.sha256(image.read_bytes()).hexdigest()}}}
        config.write_text(json.dumps(settings))
        volume = export(raw, "--write")
        token = secrets.token_hex(32)
        env = {**os.environ, "UNKERNEL_API_TOKEN": token, "UNKERNEL_WORKERD_REMOTE_DISKS": str(config),
               "UNKERNEL_WORKERD_IMAGES": str(images), "UNKERNEL_WORKERD_DIR": str(temp / "runtime"),
               "UNKERNEL_WORKERD_OS": "linux", "UNKERNEL_WORKERD_CPUS": "1", "UNKERNEL_WORKERD_MEMORY_MIB": "512"}
        api = port()
        cmd = [ROOT / "native/examples/workerd/serve.sh", f"--socket-addr=api=127.0.0.1:{api}"]

        def call(path, method="GET", body=None):
            req = Request(f"http://127.0.0.1:{api}" + path, method=method,
                          data=json.dumps(body).encode() if body is not None else None,
                          headers={"Authorization": "Bearer " + token})
            with urlopen(req, timeout=45) as response:
                data = response.read()
                return json.loads(data) if data else None

        with process(cmd, env=env) as worker:
            ready(api, worker)
            owner = "/v1/ssh-machines/" + secrets.token_hex(32)
            machine = call(owner, "PUT", {"guest": "alpine", "cpus": 1, "memory_mib": 512, "daily_seconds": 600})
            path = "/v1/machines/" + machine["id"]
            call(path + "/stop", "POST")

        settings["writable"] = {machine["id"]: volume}
        config.write_text(json.dumps(settings))
        with process(cmd, env=env) as worker:
            ready(api, worker)
            for first in [True, False]:
                call(path + "/start", "POST")
                assert call(path)["can_branch"] is False
                script = "sudo head -c 18 /dev/wdc"
                if first:
                    script = "printf workerd-disk-probe | sudo dd of=/dev/wdc conv=notrunc,fsync && " + script
                deadline = time.monotonic() + 60
                while True:
                    req = Request(f"http://127.0.0.1:{api}{path}/logs", headers={"Authorization": "Bearer " + token})
                    with urlopen(req, timeout=5) as response:
                        if b"/dev/hvc0" in response.read():
                            break
                    if time.monotonic() > deadline:
                        raise TimeoutError("Alpine shell did not boot")
                    time.sleep(0.2)
                result = call(path + "/exec", "POST", {"command": "/bin/sh", "args": ["-c", script]})
                assert result["exit_code"] == 0 and result["stdout"] == "workerd-disk-probe", result
                call(path + "/stop", "POST")
                with raw.open("rb") as backing:
                    assert backing.read(18) == b"workerd-disk-probe"
        print("Remote Alpine boot, writable attachment, clean stop and cold readback passed.")


if __name__ == "__main__":
    main()
