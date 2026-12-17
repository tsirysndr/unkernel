#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -euo pipefail
file=${1:?pass debian-dev.erofs or nixos-dev.erofs}
name=$(basename "$file" .erofs)
case "$name" in debian-dev|nixos-dev) ;; *) exit 2 ;; esac
bucket=${KW_TRY_IMAGE_BUCKET:-unkernel-try-images}
endpoint=${AWS_ENDPOINT_URL:?set the R2 endpoint}
hash=$(sha256sum "$file" | cut -d' ' -f1)
key="distros/$name-${hash:0:16}.erofs"
aws s3 cp "$file" "s3://$bucket/$key" --endpoint-url "$endpoint" --content-type application/octet-stream --cache-control 'public, max-age=31536000, immutable' --only-show-errors
uv run --with boto3 python "$(dirname "$0")/../scripts/publish-disk-parts.py" --bucket "$bucket" --endpoint "$endpoint" "$key" >&2
printf '{"sha256":"%s","size":%s,"imageId":"%s-%s"}\n' "$hash" "$(stat -c %s "$file")" "$name" "${hash:0:16}"
