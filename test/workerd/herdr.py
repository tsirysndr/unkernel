#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Test the Herdr SSH bridge against an Alpine guest and the pinned release."""
import hashlib
import json
import os
import secrets
import subprocess
import tempfile
from contextlib import ExitStack
from pathlib import Path

from sdk import ORIGIN, key_for
from ssh import GATEWAY, ROOT, port, process, ready
from unkernel_sdk import Client


def main(archive):
    data = archive.read_bytes()
    assert hashlib.sha256(data).hexdigest() == "7ea2d4a3ed1d5b8b93331f72666aabf6e219dc73c1791a84ab4ff4a6ef93483d"
    with tempfile.TemporaryDirectory() as directory, ExitStack() as services:
        temp = Path(directory)
        api_port, ssh_port, admin_port = port(), port(), port()
        api, admin = f"http://127.0.0.1:{api_port}", f"http://127.0.0.1:{admin_port}"
        config = temp / "gateway.toml"
        config.write_text(f'listen = "127.0.0.1:{ssh_port}"\nadmin-listen = "127.0.0.1:{admin_port}"\n'
                          f'api = "{api}"\nhost-key = "{temp}/host"\ngateway-database = "{temp}/gateway.sqlite"\n'
                          'guest = "alpine"\ncpus = 1\nnetwork = false\nmemory-mib = 512\n')
        env = {**os.environ, "UNKERNEL_API_TOKEN": secrets.token_hex(32), "UNKERNEL_ADMIN_TOKEN": "test-admin",
               "UNKERNEL_WORKSPACE_ORIGIN": ORIGIN, "UNKERNEL_WORKERD_DIR": directory}
        cmd = [ROOT / "native/examples/workerd/serve.sh", f"--socket-addr=api=127.0.0.1:{api_port}"]
        ready(api_port, services.enter_context(process(cmd, env=env)))
        ready(ssh_port, services.enter_context(process([GATEWAY, "ssh-server", "--config", config], env=env)))
        _, _, owner_key = key_for(temp, "owner", ssh_port, admin)
        _, _, stranger_key = key_for(temp, "stranger", ssh_port, admin)

        def ssh(*args, user="alpine", input=b""):
            return subprocess.run(
                ["ssh", "-F", "/dev/null", "-T", "-i", temp / "owner", "-o", "BatchMode=yes",
                 "-o", "IdentitiesOnly=yes", "-o", f"UserKnownHostsFile={temp}/known_hosts",
                 "-p", str(ssh_port), user + "@127.0.0.1", *args],
                input=input, capture_output=True, timeout=145,
            )

        # Platform discovery admits the normal SSH sandbox. Use the SDK to
        # stage the binary there when testing an image built before Herdr.
        platform = ssh("uname -sm")
        assert platform.returncode == 0 and platform.stdout.strip() == b"Linux aarch64", platform
        owner = Client(owner_key["token"], base_url=admin)
        stranger = Client(stranger_key["token"], base_url=admin)
        info, = owner.list()
        assert stranger.list() == []
        sandbox = owner.sandbox(info["key"])
        if not os.getenv("UNKERNEL_TEST_HERDR_BOOTSTRAP") and ssh("hc --version").returncode != 0:
            upload = 1024 * 1024
            for index, offset in enumerate(range(0, len(data), upload)):
                sandbox.write_file(f"/tmp/hc.part{index:04d}", data[offset:offset + upload])
            result = sandbox.exec("/bin/sh", ["-c",
                "cat /tmp/hc.part* | tar -xz -C /tmp herdr-core && "
                "sudo install -m 755 /tmp/herdr-core /usr/local/bin/herdr-core"])
            assert result["exit_code"] == 0, result
        version = ssh("hc --version")
        assert version.returncode == 0 and b"0.1.23" in version.stdout, version
        assert ssh("hc connect; id").returncode == 255
        assert ssh("hc connect", user="ui").returncode == 255

        query = b'{"id":1,"method":"server.status","params":{}}\n'
        wrapper = """sh -c 'p=$(command -v herdr-core) || p=$HOME/.local/bin/herdr-core; [ -x "$p" ] || { echo "herdr-core is not installed here" >&2; exit 127; }; exec "$p" connect'"""
        for command in ("hc connect", wrapper):
            reply = ssh(command, input=query)
            assert reply.returncode == 0, reply
            message = json.loads(reply.stdout)
            assert message["id"] == 1 and "result" in message, reply
        sandbox.stop()
        reply = ssh("hc connect", input=query)
        assert reply.returncode == 0 and json.loads(reply.stdout)["id"] == 1, reply
        assert stranger.list() == []
        print("PASS Herdr discovery, version, JSON-RPC, SSH EOF, wake and guest ownership")


if __name__ == "__main__":
    import sys
    main(Path(sys.argv[1]))
