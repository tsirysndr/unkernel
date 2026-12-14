# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Move a real SSH guest between two workers after a capacity refusal."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
import argparse
import fcntl
import time
import json
import os
import sqlite3
import subprocess
import tempfile
import secrets
import urllib.request
from pathlib import Path

from api import RUNNER, Server
from ssh import gateway, ssh


def check(root, template):
    src_db, dst_db = root/"source.sqlite", root/"target.sqlite"
    src, dst = Server(src_db), Server(dst_db)
    try:
        subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", root/"owner"], check=True)
        with gateway(src, root, template) as port:
            before = ssh(root,port,"owner","echo migration-proof > ~/migration-test; sync; exit\n")
            assert before.returncode == 0, before.stdout
            original, = src.call("GET")
            id = original["id"]
            src.call("POST", "/"+id+"/stop", status=200)
            src.wait("/"+id, lambda m:m["state"]=="exited")
            subprocess.run([RUNNER,"join",dst.url.removesuffix("/v1/machines"),"--config",root/"gateway.toml"],
                env=dict(os.environ,UNKERNEL_API_TOKEN=src.token,UNKERNEL_WORKER_TOKEN=dst.token),check=True)
            with closing(sqlite3.connect(src_db)) as db, db:
                owner, daily, day, used = db.execute("select fingerprint,daily_seconds,day,used from ssh_accounts").fetchone()
                # Reserve every source CPU without booting unrelated guests in this test.
                db.execute("insert into ssh_relocations(transfer,owner,phase,manifest,path) values('fixture','fixture','receiving',?,'')",
                           (json.dumps({"cpus":4096}),))
            with closing(sqlite3.connect(dst_db)) as db, db:
                db.execute("insert into ssh_relocations(transfer,owner,phase,manifest,path) values('fixture','fixture','receiving',?,'')",
                           (json.dumps({"cpus":4096}),))
            denied=ssh(root,port,"owner")
            assert denied.returncode==1 and "no worker can start alpine right now (2 at capacity)" in denied.stdout,denied.stdout
            with closing(sqlite3.connect(dst_db)) as db, db:
                db.execute("delete from ssh_relocations where transfer='fixture'")
            # Leave one verified block on the destination, exactly as a gateway
            # interrupted between chunks would. A fresh connection must resume.
            move=secrets.token_hex(32)
            def request(server, dbpath, op, **kwargs):
                with closing(sqlite3.connect(dbpath)) as db, db:
                    node,=db.execute("select id from ssh_node").fetchone()
                url=server.url.replace("/v1/machines",f"/v1/ssh-relocations/{owner}/{move}/{op}")
                req=urllib.request.Request(url, data=json.dumps(dict(node=node,**kwargs)).encode(),
                    headers={"Authorization":"Bearer "+server.token,"Content-Type":"application/json"})
                with urllib.request.urlopen(req,timeout=30) as reply: return json.load(reply)
            with closing(sqlite3.connect(root/"gateway.sqlite")) as db, db:
                dest,=db.execute("select slot from ssh_workers where slot!='primary'").fetchone()
                db.execute("insert into ssh_moves values(?,?,?,?)",(owner,move,"primary",dest))
            manifest=request(src,src_db,"export")
            assert request(dst,dst_db,"prepare",manifest=manifest)==0
            first=request(src,src_db,"read",offset=0)
            assert request(dst,dst_db,"write",**first)>0
            src.call("POST","/"+id+"/start",status=409)
            # Two SSH clients arrive while another gateway still holds the lock.
            lock_path = root / "gateway.sqlite.relocations" / owner
            with ThreadPoolExecutor(2) as pool, lock_path.open("a") as lock:
                fcntl.flock(lock, fcntl.LOCK_EX)
                clients = [pool.submit(ssh, root, port, "owner", "cat ~/migration-test; exit\n")
                           for _ in range(2)]
                time.sleep(3)
                fcntl.flock(lock, fcntl.LOCK_UN)
                for client in clients:
                    after = client.result()
                    assert after.returncode == 0 and "migration-proof" in after.stdout, after.stdout
            migrated, = dst.call("GET")
            assert (migrated["id"],migrated["name"]) == (id,original["name"])
            assert not src.call("GET")
            with closing(sqlite3.connect(dst_db)) as db, db:
                key, seconds, migrated_day, charged = db.execute("select fingerprint,daily_seconds,day,used from ssh_accounts").fetchone()
                assert (key,seconds,migrated_day)==(owner,daily,day) and charged>=used
            with closing(sqlite3.connect(root/"gateway.sqlite")) as db, db:
                assert db.execute("select count(*) from ssh_registrations").fetchone()==(1,)
                assert db.execute("select count(*) from ssh_moves").fetchone()==(0,)
    finally:
        src.close()
        dst.close()


if __name__=="__main__":
    parser=argparse.ArgumentParser()
    parser.add_argument("template",type=Path)
    with tempfile.TemporaryDirectory() as tmp:
        check(Path(tmp),parser.parse_args().template.resolve())
    print("SSH migration preserved guest identity, disk and usage")
