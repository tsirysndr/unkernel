# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Browser network membership, distinct node keys and tab-scoped cleanup."""
from pathlib import Path
import sqlite3
import tempfile
import unittest
from unittest.mock import patch
import enroll


class BrowserNetworkTest(unittest.TestCase):
    def test_database_closes_on_success_and_exception(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "test.sqlite3"
            with enroll.database(path) as db:
                db.execute("CREATE TABLE sample(value)")
                db.execute("INSERT INTO sample VALUES (1)")
            with self.assertRaises(sqlite3.ProgrammingError):
                db.execute("SELECT 1")
            with self.assertRaises(ValueError), enroll.database(path) as db:
                db.execute("INSERT INTO sample VALUES (2)")
                raise ValueError("request failed")
            with self.assertRaises(sqlite3.ProgrammingError):
                db.execute("SELECT 1")
            with enroll.database(path) as db:
                self.assertEqual(db.execute("SELECT value FROM sample").fetchall(), [(1,)])

    def test_registration_and_cleanup(self):
        users, nodes = [], []

        def control(*args):
            op = args[:2]
            if op == ("policy", "get"):
                return enroll.POLICY
            if op == ("users", "list"):
                return users
            if op == ("users", "create"):
                users.append(dict(id=len(users) + 1, name=args[2]))
                return users[-1]
            if op == ("preauthkeys", "create"):
                if "--ephemeral" in args:
                    self.assertEqual(args[2:], ("--user", args[3], "--expiration", "5m", "--ephemeral"))
                    return {"key": "device-" + args[3]}
                return {"key": args[3]}
            if op == ("nodes", "list"):
                return nodes.copy()
            if op == ("nodes", "delete"):
                nodes.remove(next(n for n in nodes if str(n["id"]) == args[3]))
                return
            self.fail(args)

        def register(tab, name, group):
            reply = enroll.enroll(tab, tab, name, group)
            user = users[int(reply["authKey"]) - 1]
            nodes.append(dict(id=len(nodes) + 1, user=user, given_name=name))
            return reply

        with tempfile.TemporaryDirectory() as directory, patch.object(enroll, "STATE", Path(directory)), patch.object(enroll, "control", control):
            a, b, c = (x * 64 for x in "abc")
            shared = enroll.browser_network("1" * 64)
            other = enroll.browser_network("2" * 64)
            legacy = register(a, "fox", None)
            first = register(a, "fox", shared)
            second = register(b, "ibis", shared)
            third = register(c, "wren", other)
            for owner, instance, network in [(a, a, other), (c, a, shared), (a, "missing", shared)]:
                with self.assertRaises(ValueError):
                    enroll.device_invitation(owner, instance, network)
            self.assertEqual(enroll.device_invitation(a, a, shared), {"authKey": "device-" + first["authKey"]})
            with self.assertRaises(enroll.InvitationPending):
                enroll.device_invitation(b, b, shared)
            self.assertNotEqual(legacy["machineKey"], first["machineKey"])
            self.assertEqual(first["authKey"], second["authKey"])
            self.assertNotEqual(first["nodeKey"], second["nodeKey"])
            self.assertNotEqual(first["authKey"], third["authKey"])
            with self.assertRaises(ValueError):
                enroll.enroll(a, a, "fox", other)
            with self.assertRaises(ValueError):
                enroll.unenroll(c, a)
            self.assertEqual(enroll.unenroll(a, a, "ibis"), 1)
            self.assertEqual({n["given_name"] for n in nodes}, {"ibis", "wren"})

    def test_uses_name_assigned_by_gateway(self):
        with patch.object(enroll, "worker_client", return_value=lambda _: {"id": "instance", "state": "running", "name": "other"}):
            route = ("owner", "instance", 1000, "token", "fox")
            self.assertEqual(enroll.authorize_tab(route, "owner", "instance"), ("owner", "fox"))
            with self.assertRaises(ValueError):
                enroll.authorize_tab(route, "other", "instance")
