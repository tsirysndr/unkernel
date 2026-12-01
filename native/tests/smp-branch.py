# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Branch a live multi-core BSD or Darwin shell with the release CLI and machine API."""
import argparse
import re
import tempfile
from pathlib import Path

from api import Server


def check(guest, cpus):
    with tempfile.TemporaryDirectory() as temp:
        server = Server(Path(temp) / "machines.db")
        try:
            def expect(path, pattern, timeout=180):
                return server.wait(path + "/logs", lambda log: re.search(pattern, log), timeout)

            parent = "/" + str(server.call("POST", body={"options": {
                "os": guest, "cpus": cpus, "branchable": True,
            }}, status=201)["id"])
            server.call("POST", parent + "/start")
            expect(parent, b"login:", 360)
            server.call("POST", parent + "/stdin", b"mac\n" if guest == "xnu" else b"root\n")
            prompt = {"freebsd": b"root@freebsd:~ #", "netbsd": b"netbsd#",
                      "openbsd": b"openbsd#", "xnu": b"mac@unkernel"}
            expect(parent, prompt[guest])
            server.call("POST", parent + "/stdin", b"v=before; echo SNAP_'READY'\n")
            expect(parent, b"\nSNAP_READY")
            child = "/" + str(server.call("POST", parent + "/branch", status=201, timeout=180)["id"])
            server.call("POST", child + "/start")
            server.call("POST", parent + "/stdin", b'v=parent; echo "ORIGINAL_${v}"\n')
            expect(parent, b"\nORIGINAL_parent")
            server.call("POST", child + "/stdin", b'echo "BRANCH_${v}"; sysctl hw.ncpu\n')
            expect(child, b"\nBRANCH_before")
            expect(child, rb"\nhw\.ncpu\s*[:=]\s*" + str(cpus).encode() + rb"\b")
        finally:
            server.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("guest", choices=["freebsd", "netbsd", "openbsd", "xnu"])
    parser.add_argument("--cpus", type=int, default=2)
    args = parser.parse_args()
    check(args.guest, args.cpus)
    print(f"{args.guest}: parent and {args.cpus}-CPU child resumed independent shells")
