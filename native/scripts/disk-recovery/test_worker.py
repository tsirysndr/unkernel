# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import worker


class WakeRecovery(unittest.TestCase):
    def test_expired_attachment_recovery(self):
        with tempfile.TemporaryDirectory() as tmp:
            worker.base = Path(tmp)
            with open(Path(tmp) / "disk", "wb") as disk:
                # Identify and probe a disposable fd in this process.
                actual_readlink = os.readlink
                def identify(path):
                    if path.name == str(disk.fileno()):
                        return "/tmp/bsdkrun-ukdisk-test/disk.raw"
                    return actual_readlink(path)
                vm = {"pid": os.getpid(), "running": True}
                state = "running"
                calls = []
                def api(_, action=None):
                    if action:
                        calls.append(action)
                    return {"state": state}
                def provider(action, *args):
                    calls.append(action)
                    return {"generation": "a" * 64}
                with (patch.object(Path, "iterdir", return_value=[Path(str(disk.fileno()))]),
                      patch.object(worker.os, "readlink", side_effect=identify),
                      patch.object(worker, "provider", side_effect=provider),
                      patch.object(worker, "api", side_effect=api),
                      patch.object(worker, "release_local_disks"),
                      patch.object(worker.time, "time", side_effect=[100, 140]),
                      patch.object(worker.subprocess, "run") as probe):
                    probe.return_value = subprocess.CompletedProcess([], 42)
                    def tick():
                        worker.recover("disk-id", "instance", 4096, vm)
                    tick()
                    self.assertEqual(calls, ["status"])
                    tick()
                    self.assertEqual(calls[-2:], ["status", "stop"])
                    state = "stopping"
                    tick()
                    self.assertNotIn("release", calls)
                    state = "exited"
                    tick()
                    self.assertEqual(calls[-2:], ["release", "start"])
                    state = "running"
                    tick()
                    self.assertFalse((Path(tmp) / "disk-id.json").exists())
                    probe.return_value = subprocess.CompletedProcess([], 0)
                    tick()
                    state = "exited"
                    tick()
                    self.assertEqual(calls.count("start"), 1)


if __name__ == "__main__":
    unittest.main()
