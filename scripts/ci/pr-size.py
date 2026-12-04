#!/usr/bin/env python3
"""Lines added against lines removed in a change, as a short markdown table.

Usage: python3 -I scripts/ci/pr-size.py [--base REF] [--head REF] [--root DIR]

Reads `git diff --numstat BASE...HEAD` (defaults: `origin/main` and `HEAD`) and groups the files
into four kinds: production code, tests, docs and changelog, and everything else (lockfiles and
generated files are counted on their own line so they do not drown the rest). The report is for
people: it never fails, it only says whether the change grew or shrank the production code, which
is the number the weekend plan watches ("point, don't add").

A file counts as a test when a folder of its path is `tests`, `__tests__` or `test`, its name is
`tests.rs`, `*_tests.rs`, `*.test.ts(x)` or `*Test.kt`. Inline `#[cfg(test)]` modules inside a
production file stay with production: the diff cannot tell them apart.

In CI the output goes to the job summary. Standard library only.
"""
import argparse
import os
import subprocess
import sys

TEST_DIRS = {"tests", "__tests__", "test"}
LOCK_NAMES = {"Cargo.lock", "bun.lock", "bun.lockb", "package-lock.json", "pnpm-lock.yaml"}
CODE_EXT = {".rs", ".ts", ".tsx", ".js", ".kt", ".py", ".sh", ".sql", ".css", ".toml", ".yml", ".yaml"}
DOC_EXT = {".md", ".txt"}


def kind_of(path):
    name = os.path.basename(path)
    parts = path.split("/")
    if name in LOCK_NAMES or ".gen." in name or name.endswith("strings_catalogue.xml"):
        return "lock"
    if (
        any(p in TEST_DIRS for p in parts[:-1])
        or name == "tests.rs"
        or name.endswith("_tests.rs")
        or name.endswith((".test.ts", ".test.tsx", "Test.kt"))
    ):
        return "tests"
    ext = os.path.splitext(name)[1]
    if ext in DOC_EXT or parts[0] in ("docs", "changelog.d"):
        return "docs"
    if ext in CODE_EXT:
        return "production"
    return "other"


def numstat(root, base, head):
    out = subprocess.run(
        ["git", "-C", root, "diff", "--numstat", f"{base}...{head}"],
        check=True, capture_output=True, text=True,
    ).stdout
    rows = []
    for line in out.splitlines():
        added, removed, path = line.split("\t", 2)
        if added == "-":  # binary
            continue
        if " => " in path:  # a rename: count against the new name
            path = path.replace("{", "").replace("}", "").split(" => ")[-1].replace("//", "/")
        rows.append((path, int(added), int(removed)))
    return rows


def crate_of(path):
    parts = path.split("/")
    if parts[0] == "crates" and len(parts) > 2:
        return "/".join(parts[:3]) if parts[1] == "suite" else "/".join(parts[:2])
    return parts[0] if len(parts) > 1 else "(root)"


def report(rows):
    total = {k: [0, 0] for k in ("production", "tests", "docs", "other", "lock")}
    crates = {}
    for path, a, r in rows:
        k = kind_of(path)
        total[k][0] += a
        total[k][1] += r
        if k == "production":
            c = crates.setdefault(crate_of(path), [0, 0])
            c[0] += a
            c[1] += r
    lines = ["### Change size", "", "| Kind | Added | Removed | Net |", "|---|---:|---:|---:|"]
    labels = {
        "production": "Production code",
        "tests": "Tests",
        "docs": "Docs and changelog",
        "other": "Other",
        "lock": "Lockfiles and generated",
    }
    for k, label in labels.items():
        a, r = total[k]
        lines.append(f"| {label} | {a} | {r} | {a - r:+d} |")
    net = total["production"][0] - total["production"][1]
    lines.append("")
    if net > 0:
        lines.append(
            f"Production code grew by {net} lines. If this is not new capability, say why in the PR body."
        )
    else:
        lines.append(f"Production code did not grow (net {net:+d}).")
    if crates:
        lines += ["", "Production code by crate (largest net first):", ""]
        ranked = sorted(crates.items(), key=lambda kv: -(kv[1][0] - kv[1][1]))
        for name, (a, r) in ranked[:8]:
            lines.append(f"- `{name}`: +{a} -{r} ({a - r:+d})")
    return "\n".join(lines) + "\n"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--base", default="origin/main")
    ap.add_argument("--head", default="HEAD")
    ap.add_argument("--root", default=".")
    args = ap.parse_args()
    try:
        rows = numstat(args.root, args.base, args.head)
    except subprocess.CalledProcessError as e:
        print(f"pr-size: could not read the diff: {e.stderr.strip()}", file=sys.stderr)
        return 0  # a report, never a gate
    sys.stdout.write(report(rows))
    return 0


if __name__ == "__main__":
    sys.exit(main())
