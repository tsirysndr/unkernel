#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Bridge the worker's private Unix socket to the coordinator's forced SSH command."""
import os
import re
import socketserver
import subprocess
from http.server import BaseHTTPRequestHandler
from pathlib import Path


class Enroll(BaseHTTPRequestHandler):
    def do_GET(self):
        ids = re.fullmatch(r"/([0-9a-f]{64})/([0-9a-f]{64})", self.path)
        if not ids:
            self.send_error(404)
            return
        try:
            reply = subprocess.run(["ssh", "-T", "-o", "BatchMode=yes", "-o",
                                    "StrictHostKeyChecking=yes", "--", os.environ["UNKERNEL_WORKERD_ENROLL_SSH"],
                                    "enroll", *ids.groups()], check=True, capture_output=True, timeout=20)
        except (subprocess.SubprocessError, OSError):
            self.send_error(503, "enrollment unavailable")
            return
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(reply.stdout)))
        self.end_headers()
        self.wfile.write(reply.stdout)

    def log_message(self, *args):
        pass


if __name__ == "__main__":
    path = Path(os.environ["UNKERNEL_WORKERD_ENROLL_SOCKET"])
    with socketserver.UnixStreamServer(str(path), Enroll) as server:
        try:
            server.serve_forever()
        finally:
            path.unlink(missing_ok=True)
