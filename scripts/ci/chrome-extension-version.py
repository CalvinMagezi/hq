#!/usr/bin/env python3
"""Fails when the Chrome extension's code changed against the base without a manifest version bump.

An installed extension reloads itself only when the version the host expects differs from its own,
so an unbumped change would never reach anyone who already has it loaded.
Usage: chrome-extension-version.py [base-ref]   (default origin/main)
"""
import json
import subprocess
import sys

DIR = "packages/chrome-extension"
CODE = (
    "background.js",
    "content.js",
    "cue.js",
    "meet.js",
    "meet-bg.js",
    "watch.js",
    "popup.html",
    "popup.js",
    "link.js",  # firefox/: the Firefox build ships it under the same version
)
SHIPPED_DIRS = ("icons/",)  # files the extension loads from a subfolder ship too


def git(*args):
    return subprocess.run(["git", *args], check=True, capture_output=True, text=True).stdout


def version_at(ref):
    try:
        return json.loads(git("show", f"{ref}:{DIR}/manifest.json"))["version"]
    except subprocess.CalledProcessError:
        return None


def main():
    base = sys.argv[1] if len(sys.argv) > 1 else "origin/main"
    changed = git("diff", "--name-only", f"{base}...HEAD", "--", DIR).split()
    touched = [
        f
        for f in changed
        if f.rsplit("/", 1)[-1] in CODE or f.startswith(tuple(f"{DIR}/{d}" for d in SHIPPED_DIRS))
    ]
    if touched and version_at(base) == version_at("HEAD"):
        print(f"{DIR} changed ({', '.join(touched)}) but manifest.json still says {version_at('HEAD')}.")
        print("Bump its version so installed extensions reload.")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
