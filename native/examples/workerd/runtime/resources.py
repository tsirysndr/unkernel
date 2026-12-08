# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Report host capacity over a worker-private Unix socket."""
import json
import os
import re
import shutil
import socketserver
import subprocess
import sys
from http.server import BaseHTTPRequestHandler
from pathlib import Path

sock, directory, parent = sys.argv[1:]


class Resources(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path != "/resources":
            self.send_error(404)
            return
        try:
            if sys.platform == "darwin":
                stats = subprocess.check_output(["/usr/bin/vm_stat"], text=True, timeout=3)
                page = int(re.search(r"page size of (\d+) bytes", stats)[1])
                pages = re.findall(r"^Pages (?:free|inactive|speculative):\s+(\d+)", stats, re.M)
                memory = page * sum(map(int, pages))
            else:
                meminfo = Path("/proc/meminfo").read_text()
                memory = int(re.search(r"^MemAvailable:\s+(\d+)", meminfo, re.M)[1]) * 1024
            cpus = len(os.sched_getaffinity(0)) if hasattr(os, "sched_getaffinity") else os.cpu_count()
            body = json.dumps(dict(cpus=cpus, memory_bytes=memory, disk_bytes=shutil.disk_usage(directory).free)).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        except (OSError, ValueError, subprocess.SubprocessError):
            self.send_error(503)

    def log_message(self, *args):
        pass


try:
    with socketserver.UnixStreamServer(sock, Resources) as server:
        server.timeout = 1
        while os.getppid() == int(parent):
            server.handle_request()
finally:
    Path(sock).unlink(missing_ok=True)
    Path(sock).parent.rmdir()
