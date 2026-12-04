#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -euo pipefail
. "$(dirname "$0")/../../kernel/tools/env.sh"

ble="$root/vendor/downloads/ble-0.4.0-devel3-2.tar.xz"
fetch_verified "https://github.com/akinomyoga/ble.sh/releases/download/v0.4.0-devel3/${ble##*/}" "$ble" \
  bdcdcfff216495403adf82a701fe41675f64b64644dc77caabd3e015871ebd61
install -d "$1/usr/local/share/blesh"
tar -xJf "$ble" --strip-components=1 -C "$1/usr/local/share/blesh"
