<!--
SPDX-License-Identifier: GPL-2.0-or-later
Copyright (C) 2026 Tsiry Sandratraina
-->

# Python SDK

Requires Python 3.10+. Run `pip install .` in this directory or install it in your application's virtual environment with `pip install /path/to/unkernel/native/sdk/python`.

Generate a key in **Dashboard → API keys** and set `UNKERNEL_API_KEY`. Run `python examples/quickstart.py` to exercise commands, files, and terminal input and resize. Set `UNKERNEL_BASE_URL` to run the example against a development gateway.

```python
from unkernel_sdk import Client

client = Client()
sandbox = client.create("build-box", os="debian")
sandbox.start()
result = sandbox.exec("uname", ["-a"])
print(result["stdout"])
sandbox.stop()
```

`sandbox.pty(cols=80, rows=24)` is a synchronous WebSocket context manager. Its receive methods return `bytes` for terminal output and `str` for JSON control events. Send bytes for input and JSON text for resize. Gateway HTTP errors expose `SandboxError.status`. See the [API reference](../README.md).
