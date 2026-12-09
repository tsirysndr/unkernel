# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
import json
import os
import sys

from unkernel_sdk import Client

client = Client(base_url=os.environ.get("UNKERNEL_BASE_URL", "https://ssh.tsiry-sandratraina.com"))
sandbox = client.create("sdk-demo")
sandbox.start()

sandbox.write_file("/tmp/sdk-demo.txt", b"hello from Python\n")
result = sandbox.exec("cat", ["/tmp/sdk-demo.txt"], timeout_ms=120_000)
print(result["stdout"], end="", flush=True)
assert result["exit_code"] == 0, result["stderr"]
print(sandbox.read_file("/tmp/sdk-demo.txt").decode().strip(), flush=True)

with sandbox.pty(cols=80, rows=24) as terminal:
    frame = terminal.recv(timeout=125)
    assert isinstance(frame, str) and json.loads(frame)["type"] == "ready"
    terminal.send(json.dumps({"cols": 100, "rows": 30}))
    terminal.send(b"stty size; exit\r")
    for frame in terminal:
        if isinstance(frame, bytes):
            sys.stdout.buffer.write(frame)
            sys.stdout.buffer.flush()
sandbox.stop()
