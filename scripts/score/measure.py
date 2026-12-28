#!/usr/bin/env python3
"""What HQ did with each owner message: model calls, tokens, abilities reached and nudges.

Shared by the task runner (`score.py`) and by the "how was it in real use" report below.

    python3 scripts/score/measure.py --db path/to/vault.db --since 2026-01-01
    python3 scripts/score/measure.py --chat-cache ~/Library/WebKit/<app id>

The first reads a copy of a vault database (opened read-only). The second reads the chat pages the
desktop app has cached. Both print counts only, never message text, so the output can be pasted into
a note. The cache holds only the pages that app has loaded, so it is a sample and not the whole chat.
"""

import argparse
import collections
import json
import os
import re
import sqlite3
import statistics
import sys
from pathlib import Path

# The abilities the score counts, by tool name. A tool reached through `hq` / `hq_call` is counted
# under its own name.
ABILITIES = {
    "helpers": r"harness_session_spawn|spawn_subagents|harness_session_handoff|hq_coder",
    "computers": r"host_run|host_overview|host_list|host_agents|desk_terminal|read_script",
    "devices": r"computer_screen|phone_adb|browser|chrome|device_run",
    "canvas": r"canvas|canvas_look",
    "self_test": r"e2e|test_browser|app_test|audit",
    "documents": r"office_\w+|vault_export|file_deliver",
    "vault_write": r"vault_write_note|vault_note|vault_append_note|vault_patch_section",
    "vault_read": r"vault_read\w*|vault_search|vault_find|vault_list|brief|find|session_search",
    "web": r"web_search|web_fetch|github_read",
    "skills": r"load_skill|skill_manage",
    "tasks": r"task_\w+|initiative_\w+|report_progress",
    "reminders": r"remind_\w+|calendar_create_event|routine",
    "asked_owner": r"ask_owner",
}
GATEWAYS = {"hq", "hq_call", "hq_write", "hq_read"}
NUDGE = re.compile(
    r"^\s*(go ahead|go on|proceed|continue|keep going|approved|try again|please (try|finish)|"
    r"(are|were) you (able|done)|did you|check(ing)? (in|on)|so what|where do we stand|"
    r"seems you|so where)",
    re.I,
)
OFFER = re.compile(
    r"(want me to|shall i|should i|would you like|do you want|if you(['’]d)? like|let me know|"
    r"say the word|i can (also )?\w+ (it|that|this|them))|\?\s*$",
    re.I,
)


def meta_of(message):
    meta = message.get("meta")
    if isinstance(meta, str):
        try:
            meta = json.loads(meta)
        except ValueError:
            return {}
    return meta if isinstance(meta, dict) else {}


def tool_name(step):
    """The tool a recorded step ran, looking through the gateway tools."""
    name = step.get("name", "")
    if name not in GATEWAYS:
        return name
    args = step.get("args")
    if isinstance(args, str):
        try:
            args = json.loads(args)
        except ValueError:
            args = None
    if isinstance(args, dict) and args.get("tool"):
        return str(args["tool"])
    params = (step.get("step") or {}).get("params") or {}
    return str(params.get("tool") or name)


def abilities_of(names):
    """{ability: calls} for a list of tool names."""
    out = collections.Counter()
    for name in names:
        for ability, pattern in ABILITIES.items():
            if re.fullmatch(pattern, name):
                out[ability] += 1
    return dict(out)


def turns(messages):
    """One entry per owner message: the message and everything HQ said until the next one.

    Messages HQ posted for itself (the helper driver) do not start a turn. Messages with a `source`
    come from a connected agent and are left out, together with their replies.
    """
    out, current = [], None
    for message in sorted(messages, key=lambda m: str(m.get("created_at"))):
        meta = meta_of(message)
        if message.get("role") == "user":
            if "driver" in meta:
                continue
            if "source" in meta:
                current = None
                continue
            current = {"at": str(message.get("created_at")), "ask": message.get("content") or "", "replies": []}
            out.append(current)
        elif current is not None:
            current["replies"].append(message)
    return out


def turn_stats(turn):
    calls, bytes_in, wall, tools, timed = 0, 0, 0, [], False
    hosts, helper_starts, last = set(), 0, ""
    for reply in turn["replies"]:
        meta = meta_of(reply)
        timings = meta.get("timings")
        if timings:
            timed = True
            wall += timings.get("wall_ms") or 0
            for span in timings.get("spans") or []:
                if span.get("kind") == "model":
                    calls += 1
                    bytes_in += span.get("bytes_in") or 0
        for step in meta.get("tool_steps") or []:
            name = tool_name(step)
            tools.append(name)
            args = step.get("args")
            text = args if isinstance(args, str) else json.dumps(args or {})
            hosts.update(re.findall(r'"host"\s*:\s*"([^"]+)"', text))
            if re.fullmatch(ABILITIES["helpers"], name):
                helper_starts += 1
        last = reply.get("content") or last
    return {
        "timed": timed,
        "model_calls": calls,
        "input_tokens": bytes_in // 4,
        "wall_s": wall / 1000,
        "tools": tools,
        "abilities": abilities_of(tools),
        "hosts": len(hosts),
        "parallel": "spawn_subagents" in tools or helper_starts >= 2,
        "nudge": bool(NUDGE.search(turn["ask"])),
        "offers": bool(OFFER.search(last.strip()[-260:])),
        "silent": not last.strip(),
    }


def percentile(values, q):
    ordered = sorted(values)
    return ordered[int(q * (len(ordered) - 1))] if ordered else 0


def summarize(stats):
    timed = [s for s in stats if s["timed"]]
    calls = [s["model_calls"] for s in timed]
    reached = collections.Counter()
    for s in stats:
        reached.update(s["abilities"].keys())
    return {
        "owner_messages": len(stats),
        "with_timings": len(timed),
        "model_calls_median": percentile(calls, 0.5),
        "model_calls_mean": round(statistics.mean(calls), 1) if calls else 0,
        "model_calls_p90": percentile(calls, 0.9),
        "input_tokens_median_est": percentile([s["input_tokens"] for s in timed], 0.5),
        "wall_s_median": round(percentile([s["wall_s"] for s in timed], 0.5)),
        "tool_calls_mean": round(statistics.mean([len(s["tools"]) for s in stats]), 1) if stats else 0,
        "owner_nudges": sum(s["nudge"] for s in stats),
        "replies_ending_in_offer_or_question": sum(s["offers"] for s in stats),
        "no_reply": sum(s["silent"] for s in stats),
        "parallel_work": sum(s["parallel"] for s in stats),
        "two_or_more_computers": sum(s["hosts"] >= 2 for s in stats),
        "messages_reaching": {a: reached.get(a, 0) for a in ABILITIES},
    }


def messages_from_db(path):
    con = sqlite3.connect(f"file:{os.path.abspath(path)}?mode=ro", uri=True)
    con.row_factory = sqlite3.Row
    rows = con.execute(
        "SELECT m.message_id, m.role, m.content, m.created_at, m.meta FROM chat_messages m "
        "JOIN chat_threads t USING(thread_id) ORDER BY m.created_at"
    ).fetchall()
    con.close()
    return [dict(r) for r in rows]


def messages_from_cache(root):
    """Messages found in any cached response body under `root`, newest copy of each."""
    found = {}

    def walk(value):
        if isinstance(value, dict):
            if "message_id" in value and "role" in value:
                found[value["message_id"]] = value
                return
            value = list(value.values())
        if isinstance(value, list):
            for item in value:
                walk(item)

    files = sorted(Path(root).rglob("*-blob"), key=lambda p: p.stat().st_mtime)
    for path in files:
        try:
            walk(json.loads(path.read_bytes()))
        except (ValueError, OSError):
            continue
    return list(found.values())


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--db", help="a copy of vault.db")
    source.add_argument("--chat-cache", help="the desktop app's WebKit folder")
    parser.add_argument("--since", default="", help="ISO date; owner messages from then on")
    parser.add_argument("--until", default="9999", help="ISO date; owner messages before then")
    args = parser.parse_args(argv)
    messages = messages_from_db(args.db) if args.db else messages_from_cache(args.chat_cache)
    picked = [t for t in turns(messages) if args.since <= t["at"] < args.until]
    if not picked:
        print("no owner messages in that window", file=sys.stderr)
        return 1
    report = {"from": picked[0]["at"][:10], "to": picked[-1]["at"][:10]}
    report.update(summarize([turn_stats(t) for t in picked]))
    print(json.dumps(report, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
