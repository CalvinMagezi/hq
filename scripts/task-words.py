#!/usr/bin/env python3
"""Keeps the wording of your HQ tasks out of this repository, which anybody can read.

    task-words.py write              reads every task from your HQ and writes the list
    task-words.py write --if-old     the same, only when the list is there and a day old (pre-push)
    task-words.py match < TEXT       prints the numbers of the lines that hold a task's wording

The list is ~/.config/agent-hq/task-words ($AGENT_HQ_TASK_WORDS): the repository it is for, then
"<task id><tab><five words>" for each run of five words in a title. HQ reads the same file before
it publishes (crates/hq-core/src/private_words.rs), so the two cut text into words the same way.

Tasks about this repository may be named in it. ~/.config/agent-hq/public-tasks lists them, one
project prefix (HQ-DOCS) or task id (HQ-DOCS-004) per line. Everything else counts as private.
Neither file is ever part of the repository. No dependency outside the standard library.
"""

import json
import os
import re
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

RUN = 5  # TASK_RUN in private_words.rs
MIN_TELLING = 3  # "is it in the" says nothing about anybody
PAGE = 20  # what fits in one answer
AT_ONCE = 4
DAY = 24 * 60 * 60
CALL_TIMEOUT = 40
CONFIG = Path.home() / ".config" / "agent-hq"
LIST = Path(os.environ.get("AGENT_HQ_TASK_WORDS") or CONFIG / "task-words")
PUBLIC = LIST.with_name("public-tasks")
TRIED = LIST.with_name("task-words.tried")
REPO_LINE = "# repo: "
WORD = re.compile(rb"[a-z0-9]+")
PLAIN = set(
    "a an and are as at be been before but by can do does for from had has have if in into is it "
    "its no not of off on one only or out so than that the their them then there they this to two "
    "up was were when which while who will with you your".split()
)


def words(text):
    return [w.decode() for w in WORD.findall(text.encode("utf-8", "replace").lower())]


def runs(text):
    w = words(text)
    return [w[i : i + RUN] for i in range(len(w) - RUN + 1)]


def telling(run):
    return sum(w not in PLAIN for w in run) >= MIN_TELLING


def stop(why):
    sys.exit(f"task-words: {why}")


def git(*args):
    return subprocess.run(["git", *args], capture_output=True, check=True).stdout.decode("utf-8", "replace")


def published_runs():
    """What the published branch says already is no secret, and mostly just how HQ's code talks."""
    return {" ".join(r) for line in git("grep", "-hI", "-e", "", "origin/main").splitlines() for r in runs(line)}


def repository():
    found = re.search(r"github\.com[:/]([^/\s]+/[^/\s]+?)(?:\.git)?/?$", git("remote", "get-url", "origin").strip())
    return found.group(1) if found else stop("origin is not a GitHub address")


def page_of(offset, limit):
    call = ["hq", "task", "list", "--sort", "created", "--limit", str(limit), "--offset", str(offset)]
    try:
        out = subprocess.run(call, capture_output=True, text=True, timeout=CALL_TIMEOUT)
    except (OSError, subprocess.TimeoutExpired) as e:
        stop(f"HQ did not answer ({type(e).__name__}); the list is as it was")
    if out.returncode:
        stop("`hq task list` failed (is HQ reachable, and new enough for --offset?); the list is as it was")
    page = json.loads(out.stdout)
    return page["tasks"], page["total"]


def tasks_between(offset, end):
    tasks, limit = {}, PAGE
    while offset < end:
        rows, _ = page_of(offset, min(limit, end - offset))
        # A reply over HQ's size limit can lose rows from its middle, with a line of text in their place.
        if not all(isinstance(t, dict) for t in rows):
            if limit == 1:
                stop("HQ leaves tasks out of its answer; the list is as it was")
            limit = max(1, limit // 2)
            continue
        if not rows:
            break
        tasks.update((t["display_id"], t["title"]) for t in rows)
        offset += len(rows)
    return tasks


def all_tasks():
    _, total = page_of(0, 1)
    tasks = {}
    with ThreadPoolExecutor(AT_ONCE) as pool:
        for part in pool.map(lambda at: tasks_between(at, min(at + PAGE, total)), range(0, total, PAGE)):
            tasks.update(part)
    if not tasks or len(tasks) < total:
        stop(f"HQ named {len(tasks)} of its {total} tasks; the list is as it was")
    return tasks


def write():
    if not PUBLIC.is_file():
        stop(f"first list the projects that are about this repository in {PUBLIC}, one task prefix per line")
    lines = (line.strip() for line in PUBLIC.read_text().splitlines())
    public = {line.upper() for line in lines if line and not line.startswith("#")}
    tasks = all_tasks()
    private = {i: t for i, t in tasks.items() if i.upper() not in public and i.upper().rsplit("-", 1)[0] not in public}
    known = published_runs()
    kept = {}
    for task, title in private.items():
        for run in runs(title):
            text = " ".join(run)
            if telling(run) and text not in known:
                kept.setdefault(text, task)
    draft = LIST.with_name(f"{LIST.name}.{os.getpid()}")
    with os.fdopen(os.open(draft, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "w") as f:
        f.write(f"{REPO_LINE}{repository()}\n")
        f.writelines(f"{task}\t{text}\n" for text, task in kept.items())
    draft.replace(LIST)
    print(f"task-words: {len(private)} of {len(tasks)} tasks are kept out of this repository")


def age(path):
    return time.time() - path.stat().st_mtime if path.exists() else float("inf")


def match():
    lines = LIST.read_text().splitlines()
    if not lines or not lines[0].startswith(REPO_LINE):
        stop(f"{LIST} does not name its repository; write it again")
    kept = {}
    for number, line in enumerate(lines[1:], 2):
        task, _, text = line.partition("\t")
        if text.count(" ") != RUN - 1:
            stop(f"line {number} of {LIST} is broken; write it again")
        kept[text] = task
    found = set()
    for number, line in enumerate(sys.stdin.buffer.read().decode("utf-8", "replace").split("\n"), 1):
        tasks = {kept[t] for t in map(" ".join, runs(line)) if t in kept}
        if tasks:
            print(number)
            found |= tasks
    if found:
        print(f"This reads like your own HQ task {', '.join(sorted(found))}. Make up another example.", file=sys.stderr)
        print(f"If that task is about this repository, add its id to {PUBLIC} and run", file=sys.stderr)
        print("scripts/task-words.py write.", file=sys.stderr)


def main(args):
    if args == ["match"]:
        match()
    elif args == ["write"]:
        write()
    elif args == ["write", "--if-old"]:
        if LIST.exists() and min(age(LIST), age(TRIED)) > DAY:
            TRIED.touch(mode=0o600)
            write()
    else:
        stop(__doc__)


if __name__ == "__main__":
    main(sys.argv[1:])
