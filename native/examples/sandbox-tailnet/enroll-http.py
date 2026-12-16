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
    with enroll.database(enroll.GATEWAY, uri=True) as db:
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

    def route(self, device=False):
        """The (slot, tab, account, instance) a request addresses, or None after replying."""
        match = PATH.fullmatch(self.path.removesuffix("/device") if device else self.path)
        auth = self.headers.get("Authorization", "")
        if not match:
            self.reply(404, {"error": "not found"})
            return None
        token = auth[7:] if auth.startswith("Bearer ") else None
        try:
            slot = token and worker_slot(token)
            # A browser tab worker's token selects its ssh_tabs row instead.
            tab = None if slot or not token else enroll.tab_route(token)
        except sqlite3.OperationalError:
            self.reply(503, {"error": "Enrollment database temporarily unavailable"})
            return None
        if not slot and not tab:
            self.reply(401, {"error": "worker authentication required"})
            return None
        return (slot, tab, *match.groups())

    def do_POST(self):
        device = self.path.endswith("/device")
        route = self.route(device)
        if route is None:
            return
        slot, tab, account, instance = route
        try:
            network = None
            if device and not tab:
                raise ValueError("browser authentication required")
            if tab:
                owner, name = enroll.authorize_tab(tab, account, instance)
                secret = self.headers.get("X-Unkernel-Browser-Network")
                if secret is not None:
                    network = enroll.browser_network(secret)
            else:
                owner, name = enroll.authorize(slot, account, instance)
            keys = (enroll.device_invitation(owner, instance, network) if device
                    else enroll.enroll(owner, instance, name, network))
        except enroll.InvitationPending:
            return self.reply(429, {"error": "Wait 30 seconds before generating another command"})
        except Exception as exc:
            return self.reply(403, {"error": "Enrollment refused (" + type(exc).__name__ + ")"})
        self.reply(200, {**keys, "server": PUBLIC})

    def do_DELETE(self):
        # Releases the instance's node, e.g. when the gateway reaps a closed tab.
        route = self.route()
        if route is None:
            return
        slot, tab, account, instance = route
        try:
            if tab:
                owner = enroll.authorize_tab_release(tab, account, instance)
                removed = enroll.unenroll(owner, instance, tab[4])
            else:
                owner = enroll.authorize_release(slot, account)
                removed = enroll.unenroll(owner, instance)
        except Exception as exc:
            return self.reply(403, {"error": "Release refused (" + type(exc).__name__ + ")"})
        self.reply(200, {"removed": removed})

    def log_message(self, fmt, *args):
        # Paths carry account fingerprints; log the status only.
        if args and str(args[1]) != "200":
            super().log_message("enrollment %s", args[1])


if __name__ == "__main__":
    os.umask(0o077)
    ThreadingHTTPServer(LISTEN, Handler).serve_forever()
