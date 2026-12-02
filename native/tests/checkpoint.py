# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Save a live Alpine shell and its dirty data disk, then resume both twice."""
from pathlib import Path
import subprocess
import tempfile


def boot(options, script, marker):
    command = ["target/release/unkernel", "boot", *options, "--timeout", "120",
               "--input-delay", "2", "--input", script]
    result = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=135)
    if result.returncode or marker not in result.stdout:
        raise RuntimeError(result.stdout.decode(errors="replace")[-4000:])


with tempfile.TemporaryDirectory() as temp:
    state = Path(temp) / "running.kw"
    disk = Path(temp) / "data.img"
    boot(["--net=none", "--save", state, "--data", disk],
         "value=before; echo disk-state >/tmp/kw-ram; echo persisted > ~/kw-disk; sync\\n"
         "{1}{save}{2}value=after; rm -f ~/kw-disk /tmp/kw-ram; poweroff -f\\n",
         b"Saved guest checkpoint")
    for _ in range(2):
        boot(["--restore", state, "--data", disk],
             'test ! -e /sys/class/net/eth0 && test "$value" = before && grep -qx disk-state /tmp/kw-ram && '
             "grep -qx persisted ~/kw-disk && echo RESUMED_'OK'; poweroff -f\\n",
             b"\nRESUMED_OK")
    print("Restored shell state, RAM and the disk overlay twice")
