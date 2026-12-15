# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Bundle the shared content script for Chrome and Firefox."""
import json
from pathlib import Path
import sys
from zipfile import ZIP_DEFLATED, ZipFile

source = Path(__file__).resolve().parent
output = Path(sys.argv[1])
output.mkdir(parents=True, exist_ok=True)
for browser in ("chrome", "firefox"):
    manifest = json.loads((source / "manifest.json").read_text())
    if browser == "firefox":
        manifest["browser_specific_settings"] = {
            "gecko": {
                "id": "open-in-unkernel@tsiry-sandratraina.com",
                "strict_min_version": "140.0",
                "data_collection_permissions": {"required": ["browsingActivity"]},
            },
            "gecko_android": {"strict_min_version": "142.0"},
        }
    with ZipFile(output / f"unkernel-{browser}.zip", "w", ZIP_DEFLATED) as archive:
        archive.writestr("manifest.json", json.dumps(manifest, indent=2) + "\n")
        for asset in ("repository.js", "repository.css", *manifest["icons"].values()):
            archive.write(source / asset, asset)
