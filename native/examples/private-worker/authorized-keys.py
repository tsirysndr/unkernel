#!/usr/bin/python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""OpenSSH AuthorizedKeysCommand, run as the gateway database owner."""
from contextlib import closing
import re
import sqlite3
import sys

if len(sys.argv) == 2:
    key = "ssh-ed25519 " + sys.argv[1]
    with closing(sqlite3.connect("file:/var/lib/unkernel-gateway/gateway.sqlite3?mode=ro", uri=True)) as db:
        row = db.execute("SELECT slot,port FROM ssh_private_workers WHERE public_key=?", (key,)).fetchone()
    if row and re.fullmatch("private-[a-f0-9]{32}", row[0]) and 32000 <= row[1] <= 44999:
        print(f'restrict,port-forwarding,permitlisten="127.0.0.1:{row[1]}",permitopen="127.0.0.1:28448",'
              f'command="/usr/local/lib/unkernel-byoc/enroll {row[0]}" {key}')
