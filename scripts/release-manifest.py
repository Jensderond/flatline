#!/usr/bin/env python3
"""Writes latest.json, which tells every Flatline what the newest version is and where to get it. For release.sh."""

import hashlib
import json
import sys
from pathlib import Path

version, download, archive, image, notes = sys.argv[1:]


def target(file):
    file = Path(file)
    data = file.read_bytes()
    return {"url": f"{download}/{file.name}", "size": len(data), "sha256": hashlib.sha256(data).hexdigest()}


# Goes up with every version, as 1.2.3 is 1002003.
major, minor, patch = (int(part) for part in version.split("."))
manifest = {
    "schema": 1,
    "app": "flatline",
    "artifact": "app",
    "channel": "stable",
    "sequence": (major * 1000 + minor) * 1000 + patch,
    "release": {
        "version": version,
        "rollout_percent": 100,
        "required": False,
        "notes": Path(notes).read_text().strip(),
        # The second one is for a copy that can't replace itself.
        "targets": {"darwin-aarch64": target(archive), "macos-arm64-dmg": target(image)},
    },
}
print(json.dumps(manifest, indent=2))
