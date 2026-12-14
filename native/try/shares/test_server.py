# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
from contextlib import closing
import hashlib
import os
import sqlite3
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from aiohttp import web
from aiohttp.test_utils import TestClient, TestServer

from server import BASE, create_app


class SnapshotAccess(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        gateway = Path(temp.name) / "gateway.db"
        self.owner = "a" * 32
        self.other = "b" * 32
        with closing(sqlite3.connect(gateway)) as db, db:
            db.executescript(
                "CREATE TABLE ssh_tab_links(link_hash, owner, instance); CREATE TABLE ssh_tabs(owner, instance, state);"
            )
            for key in (self.owner, self.other):
                db.execute(
                    "INSERT INTO ssh_tab_links VALUES(?,?,?)",
                    (hashlib.sha256(key.encode()).hexdigest(), key, key),
                )
                db.execute("INSERT INTO ssh_tabs VALUES(?,?,'live')", (key, key))
        storage = {}

        async def object_io(request):
            self.assertEqual(request.headers["Authorization"], "Bearer backend")
            if request.method == "PUT":
                storage[request.path] = await request.read()
                return web.Response(status=201)
            return web.Response(body=storage[request.path])

        objects = web.Application()
        objects.router.add_route("*", "/{id}/{part}", object_io)
        backend = TestServer(objects)
        await backend.start_server()
        self.addAsyncCleanup(backend.close)
        env = patch.dict(
            os.environ,
            {
                "SHARE_DB": str(Path(temp.name) / "shares.db"),
                "GATEWAY_DB": str(gateway),
                "PUBLIC_ORIGIN": "http://localhost",
                "STORAGE_URL": str(backend.make_url("")).rstrip("/"),
                "STORAGE_SECRET": "backend",
            },
        )
        env.start()
        self.addCleanup(env.stop)
        self.client = TestClient(TestServer(create_app()))
        await self.client.start_server()
        self.addAsyncCleanup(self.client.close)

    async def test_owner_controls_and_immutable_public_copy(self):
        manifest = dict(
            distro="alpine",
            system="linux",
            disk=4,
            ram=0,
            image="test",
            cpus=1,
            mem=512,
            days=1,
        )
        publisher = {"Authorization": "Bearer " + self.owner}
        self.assertEqual((await self.client.post(BASE, json=manifest)).status, 401)
        created = await self.client.post(BASE, json=manifest, headers=publisher)
        self.assertEqual(created.status, 200)
        share = {"X-Share-Id": (await created.json())["id"]}
        authorized = {**share, **publisher}
        other = {**share, "Authorization": "Bearer " + self.other}
        self.assertEqual(
            (await self.client.get(BASE + "/read", headers=share)).status, 404
        )
        part = BASE + "/parts/0"
        self.assertEqual(
            (await self.client.put(part, headers=other, data=b"evil")).status, 403
        )
        self.assertEqual(
            (await self.client.put(part, headers=authorized, data=b"bad")).status, 400
        )
        self.assertEqual(
            (await self.client.put(part, headers=authorized, data=b"root")).status, 204
        )
        self.assertEqual(
            (await self.client.put(part, headers=authorized, data=b"edit")).status, 204
        )
        self.assertEqual(
            await (await self.client.get(part, headers=share)).read(), b"root"
        )
        self.assertEqual((await self.client.delete(BASE, headers=other)).status, 403)
        self.assertEqual(
            (await self.client.delete(BASE, headers=authorized)).status, 204
        )
        self.assertEqual((await self.client.get(part, headers=share)).status, 404)

    async def test_compressed_transfer_uses_wire_size(self):
        import gzip

        payload = gzip.compress(b"disk" * 1024)
        manifest = dict(
            distro="alpine",
            system="linux",
            disk=4096,
            ram=0,
            image="test",
            cpus=1,
            mem=512,
            days=1,
            gzipBytes=len(payload),
        )
        owner = {"Authorization": "Bearer " + self.owner}
        for invalid in (0, True, 4097):
            response = await self.client.post(
                BASE, json={**manifest, "gzipBytes": invalid}, headers=owner
            )
            self.assertEqual(response.status, 400)
        response = await self.client.post(BASE, json=manifest, headers=owner)
        self.assertEqual(response.status, 200)
        share = {"X-Share-Id": (await response.json())["id"]}
        response = await self.client.put(
            BASE + "/parts/0", headers={**owner, **share}, data=payload
        )
        self.assertEqual(response.status, 204)
        metadata = await (await self.client.get(BASE + "/read", headers=share)).json()
        self.assertEqual(metadata["gzipBytes"], len(payload))
        self.assertEqual(metadata["disk"], 4096)


class ShareDatabaseLifetime(unittest.IsolatedAsyncioTestCase):
    async def test_failed_startup_closes_share_database(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)
            share = sqlite3.connect(path / "shares.db")
            error = sqlite3.OperationalError("gateway unavailable")
            with patch.dict(os.environ, SHARE_DB=str(path / "shares.db"), GATEWAY_DB=str(path / "missing")), \
                 patch("server.sqlite3.connect", side_effect=[share, error]):
                app = create_app()
                app.freeze()
                with self.assertRaises(sqlite3.OperationalError):
                    await app.startup()
                with self.assertRaises(sqlite3.ProgrammingError):
                    share.execute("SELECT 1")
