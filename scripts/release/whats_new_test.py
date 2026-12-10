#!/usr/bin/env python3
"""Tests whats_new.py on a throwaway git repository. No network. Run: python3 -I scripts/release/whats_new_test.py"""

import json
import os
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.path.join(HERE, "whats_new.py")


class Repo:
    def __init__(self, path):
        self.path = path
        self.run("init", "-q", "-b", "main")
        self.run("config", "user.email", "t@example.com")
        self.run("config", "user.name", "t")
        self.run("config", "commit.gpgsign", "false")
        self.n = 0

    def run(self, *args):
        return subprocess.run(["git", "-C", self.path, *args], check=True, capture_output=True, text=True).stdout

    def commit(self, subject, path="crates/hq-core/src/lib.rs", body=""):
        self.n += 1
        full = os.path.join(self.path, path)
        os.makedirs(os.path.dirname(full), exist_ok=True)
        with open(full, "a") as f:
            f.write(f"{self.n}\n")
        self.run("add", "-A")
        self.run("commit", "-q", "-m", subject + ("\n\n" + body if body else ""))

    def tag(self, name):
        self.run("tag", name)


def generate(repo, build, pr_lines=None, extra=()):
    out = os.path.join(repo.path, "..", f"out-{build}.json")
    cmd = [sys.executable, "-I", SCRIPT, "--build", str(build), "--version", f"0.9.1-main.{build}", "--date", "2026-12-09",
           "--repo-dir", repo.path, "--out", out, *extra]
    if pr_lines is not None:
        lines = os.path.join(repo.path, "..", "pr-lines.json")
        with open(lines, "w") as f:
            json.dump(pr_lines, f)
        cmd += ["--pr-lines", lines]
    subprocess.run(cmd, check=True, capture_output=True, text=True)
    with open(out) as f:
        return json.load(f)


class WhatsNew(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        root = os.path.join(self.tmp.name, "r")
        os.makedirs(root)
        self.repo = Repo(root)
        self.repo.commit("start")
        self.repo.tag("v0.9.1-main.10")

    def test_titles_become_lines_with_areas_and_the_pr_number(self):
        r = self.repo
        r.commit("Desktop: sidebar keeps its place (#7)")
        r.commit("Phone: search keeps its place (#8)")
        r.commit("Chat: camera tile", path="apps/android/app/x.kt")
        r.commit("Database pool opens lazily (#9)")
        r.commit("E2e: a wait action (#10)")
        doc = generate(r, 20)
        self.assertEqual(doc["build"], 20)
        entries = doc["releases"][0]["entries"]
        self.assertEqual(
            [(e["area"], e["text"], e.get("pr")) for e in entries],
            [("desktop", "Sidebar keeps its place", 7), ("phone", "Search keeps its place", 8), ("phone", "Chat: camera tile", None),
             ("hq", "Database pool opens lazily", 9), ("engine", "E2E: a wait action", 10)],
        )

    def test_housekeeping_and_quiet_paths_are_left_out(self):
        r = self.repo
        r.commit("CI: cache the toolchain (#1)")
        r.commit("Explain the release flow", path="docs/RELEASING.md")
        r.commit("Add a guard test", path="tests/guard.rs")
        r.commit("Refactor: split the router (#2)")
        r.commit("Something people notice (#3)")
        entries = generate(r, 20)["releases"][0]["entries"]
        self.assertEqual([e["text"] for e in entries], ["Something people notice"])

    def test_a_conventional_title_loses_its_type_and_work_about_the_work_is_left_out(self):
        r = self.repo
        r.commit("fix(desktop): start the helper host with the tool folders on PATH (#1)", path="crates/hq-core/src/lib.rs")
        r.commit("feat: the chat keeps its place (#2)")
        r.commit("Audit: the assistant, agents working together, and scale (#3)")
        r.commit("Docs and website: one chat, topics and Undo (#4)")
        r.commit("Code health: drop unused deps (#5)")
        r.commit("Fixed a real problem (#6)")
        entries = generate(r, 20)["releases"][0]["entries"]
        self.assertEqual(
            [(e["area"], e["text"]) for e in entries],
            [("desktop", "Start the helper host with the tool folders on PATH"), ("hq", "The chat keeps its place"), ("hq", "Fixed a real problem")],
        )

    def test_a_pull_request_line_replaces_the_title_and_can_hide_it(self):
        r = self.repo
        r.commit("Wave 3 plumbing (#4)")
        r.commit("Tidy the chat head (#5)")
        r.commit("Fix it (#6)")
        doc = generate(r, 20, {"4": "whats-new(desktop): Terminals open faster after an update", "5": "- Whats-New: skip"})
        entries = doc["releases"][0]["entries"]
        self.assertEqual([(e["area"], e["text"]) for e in entries], [("desktop", "Terminals open faster after an update"), ("hq", "Fix it")])

    def test_a_line_in_the_commit_message_works_without_the_api(self):
        r = self.repo
        r.commit("Plumbing (#4)", body="* inner\n\nwhats-new: The phone starts sooner\n")
        entries = generate(r, 20)["releases"][0]["entries"]
        self.assertEqual(entries[0]["text"], "The phone starts sooner")

    def test_older_releases_keep_their_own_lines_newest_first_and_empty_ones_drop(self):
        r = self.repo
        r.commit("First change (#1)")
        r.tag("v0.9.1-main.12")
        r.commit("Docs only", path="docs/a.md")
        r.tag("v0.9.1-main.14")
        r.commit("Second change (#2)")
        r.tag("v0.9.1-main.16")
        r.commit("Third change (#3)")
        doc = generate(r, 20)
        self.assertEqual([(x["build"], [e["text"] for e in x["entries"]]) for x in doc["releases"]],
                         [(20, ["Third change"]), (16, ["Second change"]), (12, ["First change"])])

    def test_the_build_itself_is_listed_even_when_nothing_changed_for_the_owner(self):
        doc = generate(self.repo, 20)
        self.assertEqual(doc["releases"], [{"build": 20, "tag": "v0.9.1-main.20", "date": "2026-12-09", "entries": []}])

    def test_text_is_one_short_plain_line(self):
        r = self.repo
        r.commit("Fix\tthe\x1b[31m thing " + "word " * 80 + "(#5)")
        text = generate(r, 20)["releases"][0]["entries"][0]["text"]
        self.assertLessEqual(len(text), 200)
        self.assertNotRegex(text, r"[\x00-\x1f\x7f]")
        self.assertTrue(text.endswith("…"))

    def test_only_the_newest_releases_are_kept(self):
        r = self.repo
        for i in range(1, 6):
            r.commit(f"Change {i} (#{i})")
            r.tag(f"v0.9.1-main.{10 + i * 2}")
        doc = generate(r, 40, extra=("--max-releases", "2"))
        self.assertEqual([x["build"] for x in doc["releases"]], [40, 20, 18])


if __name__ == "__main__":
    unittest.main()
