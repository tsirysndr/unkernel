#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Run from the repository root with bun, curl and workerd on PATH.
set -eu
tmp=$(mktemp -d)
pid=
stop() { if [ -n "$pid" ]; then kill "$pid"; wait "$pid" || :; pid=; fi; }
trap 'stop; rm -r "$tmp"' EXIT
bun build test/workerd/disk.ts --target=browser --outfile="$tmp/disk.js"
cp test/workerd/disk.capnp "$tmp/"
cd "$tmp"
mkdir state
start() {
  : >control
  workerd serve disk.capnp --control-fd=3 3>control &
  pid=$!
  for i in $(seq 1 100); do
    port=$(sed -n 's/.*"port"[ ]*:[ ]*\([0-9][0-9]*\).*/\1/p' control)
    if [ -n "$port" ]; then return; fi
    kill -0 "$pid" || exit 1
    sleep 0.1
  done
  exit 1
}
start
test "$(curl -fsS -X PUT "http://127.0.0.1:$port/a")" = '[17,1,2,3,4,0]'
stop
start
test "$(curl -fsS "http://127.0.0.1:$port/a")" = '[17,1,2,3,4,0]'
test "$(curl -fsS "http://127.0.0.1:$port/b")" = '[17,17,17,0,0,0]'
test "$(curl -fsS -X DELETE "http://127.0.0.1:$port/a")" = '[17,17,17,0,0,0]'
stop
start
test "$(curl -fsS "http://127.0.0.1:$port/a")" = '[17,17,17,0,0,0]'
echo 'SQLite overlay survived workerd restart and the second sandbox retained its base data.'
