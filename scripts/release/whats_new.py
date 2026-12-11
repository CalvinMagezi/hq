#!/usr/bin/env python3
"""Writes whats-new.json: what changed in each recent release, in plain words, for the apps' popup.

    python3 -I scripts/release/whats_new.py --build N --version V --date YYYY-MM-DD --out FILE
            [--repo-dir DIR] [--head REF] [--pr-lines FILE] [--max-releases 30]

The release workflow runs it once, after the web build, and puts the file in the web build's folder, so
it ships inside the signed release like every other web file and both apps read the same copy
(docs/WHATS_NEW.md). Nothing is written by hand per release: each merged commit on main becomes one line,
its title with the trailing "(#123)" taken off. A pull request can say it better, or hide itself:

    whats-new: Terminals open faster after an update      (replaces the title)
    whats-new(phone): Search keeps its place              (replaces the title, picks the heading)
    whats-new: skip                                       (not shown: refactors, tests, CI)

The line may be in the pull request's description (--pr-lines, a JSON map from pull request number to
that one line, which the workflow fetches) or in the commit message. A change that only touches docs,
tests, scripts or CI is hidden unless it carries its own line.

Releases are the `v<x>.<y>.<z>-main.<N>` tags that are ancestors of --head. The release being built
(--build) holds the commits after the newest such tag. Every string comes from people and models, so it
is cut to length and stripped of control characters here, and the apps show it as plain text.
"""

import argparse
import json
import re
import subprocess
import sys

AREAS = ("phone", "desktop", "engine", "hq")
TAG = re.compile(r"^v\d+\.\d+\.\d+-main\.(\d+)$")
PR_SUFFIX = re.compile(r"\s*\(#(\d+)\)\s*$")
LINE = re.compile(r"^[\s>*-]*whats-new(?:\((" + "|".join(AREAS) + r")\))?\s*:\s*(.*?)\s*$", re.I)
HIDE = {"skip", "none", "no", "-", "n/a", "hidden"}
# A title that starts like this is housekeeping, not something the owner would notice.
HOUSEKEEPING = re.compile(r"^(ci|docs?|chore|tests?|release|bump|revert|refactor|build|merge|deps?)\b\s*[:(]", re.I)
# Titles about the work rather than the product: an audit, a study, a code-health round, "Docs and website: ...".
NOT_PRODUCT = re.compile(r"^(audit|study|code health|docs? and \w+|research)\b[^:]{0,30}:", re.I)
# A conventional commit title, "fix(desktop): start the host", keeps what follows the colon. The scope, when it
# is one of the headings, picks the heading; the type says nothing the owner needs.
CONVENTIONAL = re.compile(r"^(feat|fix|perf|style)(?:\(([^)]*)\))?!?:\s*(.+)$", re.I)
# Paths that never change what the owner sees.
QUIET_PATHS = ("docs/", ".github/", "scripts/", "tests/", "changelog.d/", "release/", "deny.toml", "TECHDEBT.md")
AREA_PREFIX = {"desktop": "desktop", "phone": "phone", "android": "phone", "e2e": "engine", "ekyuma": "engine"}
STRIP_PREFIX = re.compile(r"^(desktop|phone|android):\s+", re.I)
MAX_TEXT = 200


def git(repo, *args, check=True):
    done = subprocess.run(["git", "-C", repo, *args], capture_output=True, text=True, check=False)
    if check and done.returncode != 0:
        sys.exit(f"whats_new.py: git {' '.join(args)}: {done.stderr.strip()}")
    return done


def clean(text):
    """One line of plain text: no control characters, single spaces, cut at a word near MAX_TEXT."""
    text = re.sub(r"[\x00-\x1f\x7f  ]+", " ", text or "")
    text = re.sub(r"\s+", " ", text).strip()
    if len(text) > MAX_TEXT:
        text = text[: MAX_TEXT - 1].rsplit(" ", 1)[0].rstrip(",;:. ") + "…"
    return text


def release_tags(repo, head, build):
    """(number, tag) of the release tags below `build` that are ancestors of head, oldest first."""
    found = []
    for tag in git(repo, "tag", "--list", "v*-main.*").stdout.split():
        m = TAG.match(tag)
        if m and int(m.group(1)) < build:
            if git(repo, "merge-base", "--is-ancestor", tag, head, check=False).returncode == 0:
                found.append((int(m.group(1)), tag))
    return sorted(found)


def commits(repo, since, until):
    rng = f"{since}..{until}" if since else until
    out = git(repo, "log", "--first-parent", "--reverse", "--format=%H%x1f%s%x1f%b%x1e", rng).stdout
    for record in out.split("\x1e"):
        record = record.strip("\n")
        if record.strip():
            sha, subject, body = (record.split("\x1f") + ["", ""])[:3]
            yield sha.strip(), subject, body


def changed_paths(repo, sha):
    done = git(repo, "diff", "--name-only", f"{sha}^", sha, check=False)
    return [p for p in done.stdout.splitlines() if p]


def override(lines):
    """(area, text) from the first whats-new line in `lines`, or None."""
    for line in lines:
        m = LINE.match(line)
        if m:
            return (m.group(1) or "").lower() or None, m.group(2)
    return None


def area_of(subject, paths):
    first = re.split(r"[\s:]", subject.strip(), maxsplit=1)[0].lower()
    if first in AREA_PREFIX:
        return AREA_PREFIX[first]
    if any(p.startswith("apps/android/") for p in paths):
        return "phone"
    if any(p.startswith(("apps/desktop/", "crates/hq-desktop/")) for p in paths):
        return "desktop"
    if any(("ekyuma" in p or "e2e" in p) for p in paths):
        return "engine"
    return "hq"


def entry_of(repo, sha, subject, body, pr_lines):
    pr = None
    m = PR_SUFFIX.search(subject)
    if m:
        pr = int(m.group(1))
        subject = subject[: m.start()]
    said = override([pr_lines.get(str(pr), "")] if pr else []) or override(body.splitlines())
    paths = changed_paths(repo, sha)
    if said:
        area, text = said
        if text.lower() in HIDE:
            return None
        area = area or area_of(subject, paths)
    else:
        if HOUSEKEEPING.match(subject.strip()) or NOT_PRODUCT.match(subject.strip()):
            return None
        if paths and all(p.startswith(QUIET_PATHS) or p.endswith(".md") for p in paths):
            return None
        title = subject.strip()
        conv = CONVENTIONAL.match(title)
        scope = ""
        if conv:
            scope, title = (conv.group(2) or "").lower(), conv.group(3)
        area = AREA_PREFIX.get(scope) or area_of(title if conv else subject, paths)
        text = STRIP_PREFIX.sub("", title)
    text = clean(text)
    if not text:
        return None
    text = "E2E" + text[3:] if text.lower().startswith("e2e") else text[0].upper() + text[1:]
    entry = {"area": area, "text": text}
    if pr:
        entry["pr"] = pr
    return entry


def group(repo, since, until, pr_lines):
    seen, entries = set(), []
    for sha, subject, body in commits(repo, since, until):
        e = entry_of(repo, sha, subject, body, pr_lines)
        if e and e["text"].lower() not in seen:
            seen.add(e["text"].lower())
            entries.append(e)
    return entries


def build(repo, head, number, version, date, pr_lines, max_releases):
    tags = release_tags(repo, head, number)[-(max_releases + 1):]
    releases = []
    # The release being built: everything after the newest earlier release.
    newest = tags[-1][1] if tags else None
    releases.append({"build": number, "tag": f"v{version}", "date": date, "entries": group(repo, newest, head, pr_lines)})
    for (_, since), (n, tag) in reversed(list(zip(tags, tags[1:]))):
        entries = group(repo, since, tag, pr_lines)
        if entries:
            day = git(repo, "log", "-1", "--format=%cs", tag).stdout.strip()
            releases.append({"build": n, "tag": tag, "date": day, "entries": entries})
    return {"schema": 1, "version": version, "build": number, "date": date, "releases": releases}


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--build", type=int, required=True)
    ap.add_argument("--version", required=True)
    ap.add_argument("--date", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--repo-dir", default=".")
    ap.add_argument("--head", default="HEAD")
    ap.add_argument("--pr-lines")
    ap.add_argument("--max-releases", type=int, default=30)
    a = ap.parse_args()
    if not re.fullmatch(r"\d{4}-\d{2}-\d{2}", a.date):
        sys.exit("whats_new.py: --date must be YYYY-MM-DD")
    pr_lines = {}
    if a.pr_lines:
        with open(a.pr_lines, encoding="utf-8") as f:
            raw = json.load(f)
        pr_lines = {str(k): v for k, v in raw.items() if isinstance(v, str)}
    doc = build(a.repo_dir, a.head, a.build, a.version, a.date, pr_lines, a.max_releases)
    with open(a.out, "w", encoding="utf-8") as f:
        json.dump(doc, f, ensure_ascii=False, indent=1)
        f.write("\n")
    total = sum(len(r["entries"]) for r in doc["releases"])
    print(f"whats_new.py: {len(doc['releases'])} releases, {total} lines, build {a.build}")


if __name__ == "__main__":
    main()
