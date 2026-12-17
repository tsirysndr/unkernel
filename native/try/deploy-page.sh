#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Publish a Try page build (native/try/dist, `bun run --cwd native/try build` with
# KW_DISTROS_URL pointing at the image CDN; README.md) on the gateway host as
# a new release directory, then switch the live symlink Caddy serves,
# atomically:
#
#   native/try/deploy-page.sh [user@host[:port]]   (default root@139.84.249.226:22022)
#
# Releases live in /usr/local/share/unkernel-try-release.<id>; the live one
# is /usr/local/share/unkernel-try-live. Previous release directories remain
# available for rollback.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out="$here/dist"
target=${1:-root@139.84.249.226:22022}
host=${target%%:*}; port=${target##*:}; [ "$port" = "$target" ] && port=22
[ -f "$out/index.html" ] && [ -f "$out/guests.json" ] || { echo "no page build at $out (bun run --cwd native/try build; README.md)" >&2; exit 1; }
if ls "$out"/distros/*.erofs >/dev/null 2>&1; then echo "the build carries images in distros/: build with KW_DISTROS_URL so they come from the CDN" >&2; exit 1; fi
python3 - "$out/guests.json" "$here/src/services/debian-image.json" "$here/environments/images.json" "$here/environments/layers.json" <<'PY'
import json
import sys
import subprocess
import tempfile
from pathlib import Path

origin = "https://ssh.tsiry-sandratraina.com"
with open(sys.argv[1], encoding="utf-8") as file:
    guests = json.load(file)
if "debian" not in guests:
    raise SystemExit("The Try release must publish a Debian image")
with open(sys.argv[2], encoding="utf-8") as file:
    service = json.load(file)
base = guests["debian"]["disk"].rsplit("/", 1)[0]
guests["Debian services"] = {
    "disk": f"{base}/debian-services-{service['sha256'][:16]}.erofs",
    "size": service["size"],
    "segmented": True,
}

with open(sys.argv[3], encoding="utf-8") as file:
    for profile, image in json.load(file).items():
        os = "nixos" if profile == "nix" else "debian"
        prefix = guests[os]["disk"].rsplit("/", 1)[0]
        guests[os + " development"] = {
            "disk": f"{prefix}/{os}-dev-{image['sha256'][:16]}.erofs",
            "size": image["size"], "segmented": True,
        }

with open(sys.argv[4], encoding="utf-8") as file:
    for profile, layer in json.load(file).items():
        guests[profile + " tools"] = {"disk": f"{base}/{layer['file']}", "size": layer["size"], "segmented": True}

def fetch_range(url, segment_size=None):
    with tempfile.TemporaryDirectory() as tmp:
        headers = Path(tmp) / "headers"
        body = subprocess.check_output(["curl", "-fsS", "--max-time", "15", "--range", "0-4095",
                                        "--max-filesize", str(segment_size or 4096), "--dump-header", str(headers),
                                        "-H", "Origin: " + origin, url])
        status, *fields = headers.read_text().splitlines()
        if status.split()[1] == "200" and segment_size is not None and len(body) == segment_size:
            fields.append(f"Content-Range: bytes 0-4095/{segment_size}")
            body = body[:4096]
        elif status.split()[1] != "206":
            raise SystemExit(f"{url}: CDN did not return a partial response")
        return dict((key.lower(), value.strip()) for key, _, value in
                    (line.partition(":") for line in fields) if key), body

for name, guest in guests.items():
    if guest["disk"].startswith("https://try-images.tsiry-sandratraina.com/") and guest["size"] > 512_000_000 and not guest.get("segmented"):
        raise SystemExit(f"{name}: publish the CDN segments before deploying this image")
    if guest.get("segmented"):
        segment = 16 * 1024 * 1024
        for index in {0, (guest["size"] - 1) // segment}:
            length = min(segment, guest["size"] - index * segment)
            headers, body = fetch_range(f'{guest["disk"]}.parts/{index}.bin', length)
            if headers.get("content-range") != f"bytes 0-4095/{length}" or headers.get("access-control-allow-origin") not in (origin, "*") or len(body) != 4096:
                raise SystemExit(f"{name}: invalid CDN segment {index}")
    else:
        headers, body = fetch_range(guest["disk"])
        if (headers.get("content-range") != f"bytes 0-4095/{guest['size']}"
                or headers.get("access-control-allow-origin") not in (origin, "*") or len(body) != 4096):
            raise SystemExit(f"{name}: CDN did not serve a browser-readable disk range")
    if "kernel" in guest:
        headers, body = fetch_range(guest["kernel"])
        if headers.get("access-control-allow-origin") not in (origin, "*") or not body.startswith(b"\0asm"):
            raise SystemExit(f"{name}: CDN did not serve a browser-readable kernel")
PY
release=$(ssh -oBatchMode=yes -p "$port" "$host" 'release=$(mktemp -d /usr/local/share/unkernel-try-release.XXXXXX) && chmod 755 "$release" && printf "%s\n" "$release"')
[[ "$release" =~ ^/usr/local/share/unkernel-try-release\.[[:alnum:]]+$ ]]
echo "uploading to $host:$release"
rsync -rt --chmod=D755,F644 --checksum --link-dest=/usr/local/share/unkernel-try-live -e "ssh -oBatchMode=yes -p $port" "$out/" "$host:$release/"
ssh -oBatchMode=yes -p "$port" "$host" bash -s -- "$release" <<'REMOTE'
set -euo pipefail
release=$1
live=/usr/local/share/unkernel-try-live
if [ -d "$live/assets" ]; then
	# Keep hashed chunks available to browser tabs from the previous page.
	cp -al -n "$live/assets/." "$release/assets/"
fi
if [ -d "$live/distros" ]; then
	# Tabs that mounted the verified local image still read its original URL.
	cp -al "$live/distros" "$release/distros"
fi
ln -s "$release" "$release.next"
mv -T "$release.next" "$live"
echo "live: $(readlink "$live")"
REMOTE
curl -fsS --compressed https://ssh.tsiry-sandratraina.com/try/ | cmp - "$out/index.html"
