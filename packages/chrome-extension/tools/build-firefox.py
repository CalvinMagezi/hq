#!/usr/bin/env python3
"""Packs the Firefox build of the extension, from the same files Chrome loads.

The manifest is made from the Chrome one. Firefox needs signed add-ons: upload the zip at
addons.mozilla.org as an unlisted add-on and install the .xpi it hands back.
Usage: build-firefox.py [out-dir]   (default target/firefox-extension)
"""
import json
import sys
import zipfile
from pathlib import Path

SOURCE = Path(__file__).resolve().parent.parent
# A made-up identifier in the shape Firefox asks for. It must never change: updates follow it.
GECKO_ID = "{6f0c5b1e-3a52-4c7e-9d0a-8b2f4e1c7a93}"
FILES = (
    "background.js",
    "content.js",
    "cue.js",
    "meet.js",
    "meet-bg.js",
    "watch.js",
    "popup.html",
    "popup.js",
    "firefox/link.js",
)
# What Firefox has no such thing as, or not on Android.
NOT_HERE = ("nativeMessaging", "debugger", "tabGroups", "downloads")


def manifest():
    made = json.loads((SOURCE / "manifest.json").read_text())
    del made["key"]
    made["description"] = (
        "Lets Agent HQ on this device read and manage tabs. Pause it any time from its popup."
    )
    made["permissions"] = [p for p in made["permissions"] if p not in NOT_HERE]
    made["background"] = {"scripts": ["firefox/link.js", "meet-bg.js", "watch.js", "background.js"]}
    # Without this Firefox turns the local ws:// into wss://, which nothing answers.
    made["content_security_policy"] = {"extension_pages": "script-src 'self'; object-src 'self'"}
    made["browser_specific_settings"] = {
        "gecko": {
            "id": GECKO_ID,
            "strict_min_version": "140.0",
            # Page text and addresses go to HQ, on this device, when HQ asks.
            "data_collection_permissions": {"required": ["browsingActivity", "websiteContent"]},
        },
        "gecko_android": {"strict_min_version": "142.0"},
    }
    return made


def build(out_dir):
    made = manifest()
    out_dir.mkdir(parents=True, exist_ok=True)
    package = out_dir / f"agent-hq-firefox-{made['version']}.zip"
    icons = sorted(f"icons/{p.name}" for p in (SOURCE / "icons").glob("*.png"))
    with zipfile.ZipFile(package, "w", zipfile.ZIP_DEFLATED) as zipped:
        zipped.writestr("manifest.json", json.dumps(made, indent=2) + "\n")
        for name in (*FILES, *icons):
            zipped.write(SOURCE / name, name)
    return package


if __name__ == "__main__":
    out = sys.argv[1] if len(sys.argv) > 1 else SOURCE.parent.parent / "target/firefox-extension"
    print(build(Path(out)))
