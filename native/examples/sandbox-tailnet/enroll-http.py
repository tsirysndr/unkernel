#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Enrollment over HTTPS for workers that cannot use the SSH forced command,
such as the Cloudflare container Workers (native/examples/cloudflare).

POST /v1/sandbox-enroll/ACCOUNT/INSTANCE with the worker's machine API token
as the bearer token. The token selects the worker slot in the gateway
database, as the authorized key does for enroll; the same checks then run
(enroll.authorize, enroll.enroll). The reply names the public control URL.
"""
import hmac
import importlib.util
import json
import os
import re
import sqlite3
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

spec = importlib.util.spec_from_file_location("enroll", "/etc/unkernel-headscale/enroll.py")
enroll = importlib.util.module_from_spec(spec)
spec.loader.exec_module(enroll)

LISTEN = ("127.0.0.1", int(os.environ.get("UNKERNEL_ENROLL_HTTP_PORT", "28449")))
PUBLIC = os.environ["UNKERNEL_HEADSCALE_PUBLIC_URL"]
PATH = re.compile(r"/v1/sandbox-enroll/([a-f0-9]{64})/([a-f0-9]{64})")


def worker_slot(token):
    with sqlite3.connect(enroll.GATEWAY, uri=True) as db:
        rows = db.execute("SELECT slot, token FROM ssh_workers WHERE token IS NOT NULL").fetchall()
    slot = None
    for candidate, stored in rows:
        # Compare every row so that timing does not reveal a match.
        if hmac.compare_digest(stored.encode(), token.encode()):
            slot = candidate
    return slot


class Handler(BaseHTTPRequestHandler):
    def reply(self, status, body):
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_POST(self):
        match = PATH.fullmatch(self.path)
        auth = self.headers.get("Authorization", "")
        if not match:
            return self.reply(404, {"error": "not found"})
        token = auth[7:] if auth.startswith("Bearer ") else None
        slot = token and worker_slot(token)
        # A browser tab worker's token selects its ssh_tabs row instead.
        tab = None if slot or not token else enroll.tab_route(token)
        if not slot and not tab:
            return self.reply(401, {"error": "worker authentication required"})
        account, instance = match.groups()
        try:
            if tab:
                owner, name = enroll.authorize_tab(tab, account, instance)
            else:
                owner, name = enroll.authorize(slot, account, instance)
            keys = enroll.enroll(owner, instance, name)
        except Exception as exc:
            return self.reply(403, {"error": "Enrollment refused (" + type(exc).__name__ + ")"})
        self.reply(200, {**keys, "server": PUBLIC})

    def log_message(self, fmt, *args):
        # Paths carry account fingerprints; log the status only.
        if args and str(args[1]) != "200":
            super().log_message("enrollment %s", args[1])


if __name__ == "__main__":
    os.umask(0o077)
    ThreadingHTTPServer(LISTEN, Handler).serve_forever()
