#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
# Copyright (C) 2026 Tsiry Sandratraina
"""Create 16 MiB CDN parts from a published immutable disk using R2 server-side copies."""
import argparse
import re
from concurrent.futures import ThreadPoolExecutor

import boto3
from botocore.config import Config

PART_BYTES = 16 * 1024 * 1024


def publish(client, bucket, key):
    if not re.fullmatch(r"distros/[a-z0-9-]+-[0-9a-f]{16}\.(erofs|img|ext4)", key):
        raise ValueError(f"Expected an immutable distro disk key, got {key}")
    source = client.head_object(Bucket=bucket, Key=key)
    size = source["ContentLength"]
    prefix = key + ".parts/"
    pages = client.get_paginator("list_objects_v2")
    def sizes():
        return {entry["Key"]: entry["Size"] for page in pages.paginate(Bucket=bucket, Prefix=prefix)
                for entry in page.get("Contents", [])}

    existing = sizes()
    expected = {prefix + f"{i // PART_BYTES}.bin": min(PART_BYTES, size - i)
                for i in range(0, size, PART_BYTES)}

    def copy(index):
        start = index * PART_BYTES
        part_key = prefix + f"{index}.bin"
        length = expected[part_key]
        if existing.get(part_key) == length:
            return
        dest = dict(Bucket=bucket, Key=part_key)
        upload = client.create_multipart_upload(**dest, ContentType="application/octet-stream",
                                                CacheControl="public, max-age=31536000, immutable")
        transfer = dict(**dest, UploadId=upload["UploadId"])
        try:
            part = client.upload_part_copy(**transfer, PartNumber=1, CopySource={"Bucket": bucket, "Key": key},
                                           CopySourceRange=f"bytes={start}-{start + length - 1}")
            client.complete_multipart_upload(**transfer, MultipartUpload={
                "Parts": [{"PartNumber": 1, "ETag": part["CopyPartResult"]["ETag"]}]})
        except Exception:
            client.abort_multipart_upload(**transfer)
            raise

    with ThreadPoolExecutor(max_workers=12) as pool:
        list(pool.map(copy, range(len(expected))))
    if sizes() != expected or client.head_object(Bucket=bucket, Key=key)["ETag"] != source["ETag"]:
        raise RuntimeError(f"Inconsistent published disk {key}")
    print(f"{key}: verified {len(expected)} parts", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--endpoint", required=True)
    parser.add_argument("--bucket", required=True)
    parser.add_argument("keys", nargs="+")
    args = parser.parse_args()
    client = boto3.client("s3", endpoint_url=args.endpoint, region_name="auto",
                          config=Config(max_pool_connections=16, retries={"mode": "standard", "max_attempts": 5}))
    for disk in args.keys:
        publish(client, args.bucket, disk)
