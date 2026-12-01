# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Verify one SSH key has an independent Alpine and Debian guest."""
import argparse
from pathlib import Path
import socket
import subprocess
import tempfile

from api import Server
from ssh import gateway, ssh


def check(root, template):
    server = Server(root / "machines.db")
    try:
        subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", root / "client"], check=True)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            debian = str(sock.getsockname()[1])
        with gateway(server, root, template, "--guest-listen", f"debian=127.0.0.1:{debian}") as alpine:
            for port, guest in [(alpine, "alpine"), (debian, "debian"), (alpine, "alpine")]:
                result = ssh(root, port, "client", '. /etc/os-release; echo GUEST_"$ID"; exit\n')
                assert result.returncode == 0 and "GUEST_" + guest in result.stdout, result.stdout
            ids = {m["id"] for m in server.call("GET")}
            assert len(ids) == 2
        with gateway(server, root, template, "--guest-username", "--guest-listen", f"debian=127.0.0.1:{debian}") as shared:
            for port, user, guest in [(shared, "debian", "debian"), (shared, "alpine", "alpine"),
                                      (debian, "alpine", "alpine"), (debian, "guest", "debian")]:
                result = ssh(root, port, "client", '. /etc/os-release; echo GUEST_"$ID"; exit\n', user=user)
                assert result.returncode == 0 and "GUEST_" + guest in result.stdout, result.stdout
            assert {m["id"] for m in server.call("GET")} == ids
    finally:
        server.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--data-template", type=Path, default=Path("vendor/build/disk/kwdata.kwsparse.gz"))
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        check(Path(tmp), args.data_template.resolve())
    print("Passed per-OS guest selection and reconnect")
