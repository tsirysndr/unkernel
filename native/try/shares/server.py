# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Same-origin browser checkpoint API. Only completed uploads are readable."""

from contextlib import closing

import asyncio
import hashlib
import json
import os
import re
import secrets
import sqlite3
import time

from aiohttp import ClientSession, ClientTimeout, web

CHUNK = 8 << 20
BASE = "/v1/try-shares"
DAY = 86400


def create_app():
    locks = [asyncio.Lock() for _ in range(64)]
    transfers = asyncio.Semaphore(8)

    def owner(req, live=False):
        auth = re.fullmatch(
            r"Bearer ([0-9a-f]{32})", req.headers.get("Authorization", "")
        )
        if not auth:
            raise web.HTTPUnauthorized()
        key = hashlib.sha256(auth[1].encode()).hexdigest()
        sql = "SELECT 1 FROM ssh_tab_links l "
        if live:
            sql += "JOIN ssh_tabs t ON t.instance=l.instance AND t.owner=l.owner AND t.state='live' "
        if not gateway.execute(sql + "WHERE l.link_hash=?", (key,)).fetchone():
            raise web.HTTPForbidden()
        return key

    def lookup(req):
        token = req.headers.get("X-Share-Id", "")
        row = db.execute(
            "SELECT * FROM shares WHERE id=? AND revoked=0 AND expires>?",
            (token, time.time()),
        ).fetchone()
        if not row:
            raise web.HTTPNotFound()
        return row

    async def create(req):
        publisher = owner(req, True)
        if not req.content_length or req.content_length > 4096:
            raise web.HTTPBadRequest()
        try:
            m = await req.json()
            if not isinstance(m, dict) or not set(m) <= set(
                "distro system image disk ram gzipBytes terminal days cpus mem".split()
            ):
                raise ValueError()
            for k in ("disk", "ram", "days", "cpus", "mem"):
                if type(m[k]) is not int:
                    raise ValueError()
            raw_size = m["disk"] + m["ram"]
            size = m.get("gzipBytes", raw_size)
            if not (
                0 < m["disk"] <= raw_size <= 2 << 30
                and type(size) is int
                and 0 < size <= raw_size
                and m["days"] in (1, 7)
                and 1 <= m["cpus"] <= 64
                and 16 <= m["mem"] <= 8192
                and re.fullmatch("[a-z0-9-]{1,32}", m["distro"])
                and isinstance(m["image"], str)
                and 0 < len(m["image"]) <= 512
                and isinstance(m.get("terminal", ""), str)
                and len(m.get("terminal", "")) <= 128
                and (
                    m["system"] == "linux"
                    or (
                        not m["ram"]
                        and m["system"]
                        == m["distro"]
                        in ("freebsd", "netbsd", "openbsd")
                    )
                )
            ):
                raise ValueError()
        except (ValueError, KeyError, TypeError):
            raise web.HTTPBadRequest()
        now = int(time.time())
        with db:
            db.execute("DELETE FROM shares WHERE created < ?", (now - 9 * DAY,))
            count, reserved = db.execute(
                "SELECT count(*),coalesce(sum(size),0) FROM shares WHERE publisher=? AND created>?",
                (publisher, now - DAY),
            ).fetchone()
            total = db.execute("SELECT coalesce(sum(size),0) FROM shares").fetchone()[0]
            if count >= 12 or reserved + size > 4 << 30 or total + size > 32 << 30:
                raise web.HTTPTooManyRequests(text="Snapshot upload allowance reached")
            token = secrets.token_hex(32)
            expires = now + m["days"] * DAY
            db.execute(
                "INSERT INTO shares(id,publisher,created,expires,size,manifest) VALUES(?,?,?,?,?,?)",
                (token, publisher, now, expires, size, json.dumps(m)),
            )
        return web.json_response({"id": token, "expires": expires})

    async def list_owned(req):
        rows = db.execute(
            "SELECT id,expires FROM shares WHERE publisher=? AND revoked=0 AND expires>? AND uploaded=size ORDER BY created DESC",
            (owner(req), time.time()),
        )
        return web.json_response([dict(row) for row in rows])

    async def revoke(req):
        publisher = owner(req)
        row = lookup(req)
        if publisher != row["publisher"]:
            raise web.HTTPForbidden()
        with db:
            db.execute("UPDATE shares SET revoked=1 WHERE id=?", (row["id"],))
        return web.Response(status=204)

    async def part(req):
        upload = req.method == "PUT"
        publisher = owner(req, True) if upload else None
        row = lookup(req)
        index = int(req.match_info["index"])
        offset = index * CHUNK
        length = min(CHUNK, row["size"] - offset)
        if length <= 0 or (not upload and row["uploaded"] != row["size"]):
            raise web.HTTPNotFound()
        if upload and publisher != row["publisher"]:
            raise web.HTTPForbidden()
        url = os.environ["STORAGE_URL"] + "/" + row["id"] + "/" + str(index)
        async with transfers:
            if upload:
                async with locks[int(row["id"][:2], 16) % len(locks)]:
                    row = lookup(req)
                    if req.content_length != length:
                        raise web.HTTPBadRequest()
                    if row["uploaded"] > offset:
                        return web.Response(status=204)
                    if row["uploaded"] != offset or row["created"] < time.time() - 3600:
                        raise web.HTTPConflict()
                    data = await req.read()
                    async with session.put(url, data=data) as res:
                        if res.status != 201:
                            raise web.HTTPBadGateway(
                                text="Snapshot storage rejected upload"
                            )
                    lookup(req)
                    with db:
                        db.execute(
                            "UPDATE shares SET uploaded=uploaded+? WHERE id=?",
                            (length, row["id"]),
                        )
                    return web.Response(status=204)
            async with session.get(url) as res:
                if res.status != 200:
                    raise web.HTTPBadGateway()
                data = await res.read()
                if len(data) != length:
                    raise web.HTTPBadGateway()
                return web.Response(body=data)

    async def metadata(req):
        row = lookup(req)
        if row["uploaded"] != row["size"]:
            raise web.HTTPNotFound()
        return web.json_response(
            {**json.loads(row["manifest"]), "expires": row["expires"]}
        )

    @web.middleware
    async def origin(req, handler):
        if (
            req.headers.get("Origin", os.environ["PUBLIC_ORIGIN"])
            != os.environ["PUBLIC_ORIGIN"]
        ):
            raise web.HTTPForbidden()
        response = await handler(req)
        response.headers["Cache-Control"] = "no-store"
        return response

    app = web.Application(client_max_size=CHUNK + 1, middlewares=[origin])
    db = gateway = session = None

    async def resources(app):
        nonlocal db, gateway, session
        with closing(sqlite3.connect(os.environ["SHARE_DB"])) as db:
            db.row_factory = sqlite3.Row
            db.execute("""CREATE TABLE IF NOT EXISTS shares (
                id TEXT PRIMARY KEY, publisher TEXT, created INTEGER, expires INTEGER,
                size INTEGER, uploaded INTEGER DEFAULT 0, revoked INTEGER DEFAULT 0, manifest TEXT)""")
            uri = "file:" + os.environ["GATEWAY_DB"] + "?mode=ro"
            with closing(sqlite3.connect(uri, uri=True)) as gateway:
                async with ClientSession(
                    headers={"Authorization": "Bearer " + os.environ["STORAGE_SECRET"]},
                    timeout=ClientTimeout(total=120),
                ) as session:
                    yield

    app.cleanup_ctx.append(resources)
    app.add_routes(
        [
            web.post(BASE, create),
            web.get(BASE, list_owned),
            web.delete(BASE, revoke),
            web.get(BASE + "/read", metadata),
            web.put(BASE + r"/parts/{index:\d{1,4}}", part),
            web.get(BASE + r"/parts/{index:\d{1,4}}", part),
        ]
    )
    return app


if __name__ == "__main__":
    web.run_app(create_app(), host="127.0.0.1", port=17869, access_log=None)
