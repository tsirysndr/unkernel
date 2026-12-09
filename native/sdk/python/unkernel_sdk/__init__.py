# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Client for the Unkernel Sandbox API."""
from __future__ import annotations

import base64
import json
import os
from urllib.error import HTTPError
from urllib.parse import quote, urlencode, urlsplit, urlunsplit
from urllib.request import HTTPRedirectHandler, Request, build_opener

from websockets.sync.client import ClientConnection, connect

_ROOT = "/v1/workspaces/sdk/sandboxes"


class SandboxError(Exception):
    """An unsuccessful response from the gateway."""

    def __init__(self, status: int):
        self.status = status
        super().__init__(f"Unkernel sandbox API returned HTTP {status}")


class _NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


class Client:
    def __init__(self, api_key: str | None = None, *,
                 base_url: str = "https://ssh.tsiry-sandratraina.com"):
        self._key = api_key or os.environ.get("UNKERNEL_API_KEY")
        if not self._key:
            raise ValueError("Set UNKERNEL_API_KEY or pass api_key")
        self._url = urlsplit(base_url)
        if self._url.scheme not in ("https", "http") or not self._url.hostname or self._url.username is not None:
            raise ValueError("Pass an HTTP(S) gateway URL")
        self._opener = build_opener(_NoRedirect())

    def _request(self, path: str, method: str = "GET", body=None):
        host = urlunsplit((self._url.scheme, self._url.netloc, "", "", ""))
        headers = {"Authorization": f"Bearer {self._key}"}
        if body is not None:
            headers["Content-Type"] = "application/json"
        request = Request(host + path, data=json.dumps(body).encode() if body is not None else None,
                          headers=headers, method=method)
        try:
            with self._opener.open(request, timeout=140) as response:
                return None if response.status == 204 else json.load(response)
        except HTTPError as error:
            error.close()
            raise SandboxError(error.code) from None

    def list(self) -> list[dict]:
        return self._request(_ROOT)

    def create(self, name: str, *, os: str | None = None) -> Sandbox:
        result = self._request(_ROOT, "POST", {"name": name, "os": os})
        return self.sandbox(result["key"])

    def get(self, name: str) -> Sandbox:
        result = self._request(_ROOT + "/by-name/" + quote(name, safe=""))
        return self.sandbox(result["key"])

    def sandbox(self, key: str) -> Sandbox:
        return Sandbox(self, key)

    def _pty(self, path: str, cols: int, rows: int) -> ClientConnection:
        url = urlunsplit(("wss" if self._url.scheme == "https" else "ws", self._url.netloc,
                          path + "/pty", urlencode({"cols": cols, "rows": rows}), ""))
        return connect(url, additional_headers={"Authorization": f"Bearer {self._key}"},
                       subprotocols=["kwtty"], open_timeout=20, max_size=65_536)


class Sandbox:
    def __init__(self, client: Client, key: str):
        self._client = client
        self.key = key
        self._path = _ROOT + "/" + quote(key, safe="")

    def info(self) -> dict:
        return self._client._request(self._path)

    def start(self) -> None:
        self._client._request(self._path + "/start", "POST")

    def stop(self) -> None:
        self._client._request(self._path + "/stop", "POST")

    def restart(self) -> None:
        self._client._request(self._path + "/restart", "POST")

    def delete(self) -> None:
        instance = self.info()["instance"]
        if instance is None:
            raise SandboxError(409)
        self._client._request(self._path + "/instances/" + quote(instance, safe=""), "DELETE")

    def exec(self, command: str, args: list[str] | None = None, *, cwd: str | None = None,
             env: dict[str, str] | None = None, stdin: str | None = None,
             timeout_ms: int = 30_000) -> dict:
        options = {name: value for name, value in (("cwd", cwd), ("env", env), ("stdin", stdin))
                   if value is not None}
        return self._client._request(self._path + "/exec", "POST",
                                     {"command": command, "args": args or [], "timeout_ms": timeout_ms, **options})

    def read_file(self, path: str) -> bytes:
        result = self._client._request(self._path + "/files?" + urlencode({"path": path}))
        return base64.b64decode(result["data"], validate=True)

    def write_file(self, path: str, data: bytes) -> None:
        self._client._request(self._path + "/files?" + urlencode({"path": path}), "PUT",
                              {"data": base64.b64encode(data).decode("ascii")})

    def pty(self, *, cols: int = 80, rows: int = 24) -> ClientConnection:
        """Open a kwtty WebSocket. Send bytes for input and JSON text for resizing."""
        return self._client._pty(self._path, cols, rows)
