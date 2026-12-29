"""Tests for the task score's own logic. No HQ and no model: `python3 scripts/score/test_score.py`."""

import json
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import measure  # noqa: E402
import score  # noqa: E402


def message(n, role, content, **meta):
    return {"message_id": str(n), "role": role, "content": content, "created_at": f"2026-01-01T00:00:{n:02}", "meta": meta}


class MeasureTest(unittest.TestCase):
    def test_a_turn_is_counted_from_the_owner_message_to_the_next(self):
        spans = [{"kind": "model", "bytes_in": 400}, {"kind": "tool"}, {"kind": "model", "bytes_in": 800}]
        steps = [
            {"name": "hq", "args": '{"tool": "canvas", "args": {}}'},
            {"name": "host_run", "args": {"host": "laptop"}},
            {"name": "host_run", "args": {"host": "desktop"}},
        ]
        messages = [
            message(1, "user", "draw it"),
            message(2, "assistant", "Done. Want me to save it?", timings={"spans": spans, "wall_ms": 2000}, tool_steps=steps),
            message(3, "user", "helper finished", driver={}),
            message(4, "user", "go ahead"),
            message(5, "user", "from another agent", source={"kind": "connector"}),
            message(6, "assistant", "ok"),
        ]
        turns = measure.turns(messages)
        self.assertEqual([t["ask"] for t in turns], ["draw it", "go ahead"])
        first = measure.turn_stats(turns[0])
        self.assertEqual((first["model_calls"], first["input_tokens"], first["hosts"]), (2, 300, 2))
        self.assertEqual(first["abilities"], {"canvas": 1, "computers": 2})
        self.assertTrue(first["offers"])
        second = measure.turn_stats(turns[1])
        self.assertTrue(second["nudge"])
        self.assertTrue(second["silent"], "the other agent's reply is not counted against the owner's message")

    def test_two_helpers_count_as_parallel_work(self):
        step = {"name": "harness_session_spawn", "args": {}}
        turn = {"ask": "do both", "replies": [{"meta": {"tool_steps": [step, step]}, "content": "started"}]}
        self.assertTrue(measure.turn_stats(turn)["parallel"])


class FakeRig:
    def __init__(self, root):
        self.home, self.vault, self.project = root, root / "vault", root / "projects"
        self.vault.mkdir()
        self.project.mkdir()


class CheckTest(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.rig = FakeRig(Path(folder.name))

    def files(self, before):
        return score.new_files(self.rig, before)

    def test_only_new_or_changed_files_outside_hq_folders_count(self):
        (self.rig.vault / "seeded.md").write_text("Hill Mill")
        before = score.snapshot(self.rig.home)
        (self.rig.vault / "_data").mkdir()
        (self.rig.vault / "_data" / "log.md").write_text("Hill Mill")
        check = {"check": "file", "glob": "**/*.{md,xlsx}", "contains": ["Hill Mill"]}
        self.assertFalse(score.check_one(check, "", self.files(before), self.rig))
        with zipfile.ZipFile(self.rig.vault / "quotes.xlsx", "w") as book:
            book.writestr("xl/sharedStrings.xml", "<sst><si><t>Hill Mill</t></si></sst>")
        self.assertTrue(score.check_one(check, "", self.files(before), self.rig))

    def test_a_page_saved_outside_the_vault_and_project_still_counts(self):
        before = score.snapshot(self.rig.home)
        check = {"check": "file", "glob": "**/*.html", "contains": ["1500"]}
        for hidden in (".hq", "Library"):
            (self.rig.home / hidden).mkdir()
            (self.rig.home / hidden / "cached.html").write_text("1500")
        self.assertFalse(score.check_one(check, "", self.files(before), self.rig))
        (self.rig.home / "order.html").write_text("Milk is 1500")
        self.assertTrue(score.check_one(check, "", self.files(before), self.rig))

    def test_a_changed_list_must_keep_what_is_open_and_lose_what_is_done(self):
        note = self.rig.vault / "list.md"
        note.write_text("- [ ] fence\n- [ ] compost\n")
        before = score.snapshot(self.rig.home)
        check = {"check": "changed", "path": "vault/list.md", "contains": ["compost"], "lacks": ["- \\[ \\] fence"]}
        self.assertFalse(score.check_one(check, "", self.files(before), self.rig))
        note.write_text("- [x] fence, done on Saturday\n- [ ] compost\n")
        self.assertTrue(score.check_one(check, "", self.files(before), self.rig))

    def test_a_command_check_runs_in_the_project(self):
        (self.rig.project / "a").mkdir()
        check = {"check": "command", "cwd": "a", "cmd": ["test", "-f", "made.txt"]}
        self.assertFalse(score.check_one(check, "", [], self.rig))
        (self.rig.project / "a" / "made.txt").write_text("")
        self.assertTrue(score.check_one(check, "", [], self.rig))


class TaskFileTest(unittest.TestCase):
    def test_every_task_is_well_formed_and_names_no_tool(self):
        tasks = json.loads((score.HERE / "tasks.json").read_text())["tasks"]
        self.assertEqual(len({t["id"] for t in tasks}), len(tasks))
        tools = {name for names in score.REACH_TOOLS.values() for name in names}
        for task in tasks:
            self.assertTrue(set(task["expect"]) <= set(measure.ABILITIES), task["id"])
            if task["kind"] != "devices":  # no screen or phone here, so those are not judged
                self.assertTrue(task["finished"], task["id"])
            self.assertFalse([t for t in tools if "_" in t and t in task["ask"]], task["id"])


if __name__ == "__main__":
    unittest.main()
