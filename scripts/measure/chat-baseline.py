#!/usr/bin/env python3
"""Baseline for the Topics work: how much of a chat is helper chatter, and what a turn costs.

Read-only. Opens the vault database with mode=ro and prints counts only, never message text, so
the output is safe to paste into a note. Run it on a copy of the real database (a restored
backup), never on a live one:

    python3 scripts/measure/chat-baseline.py path/to/vault.db --threads main
    python3 scripts/measure/chat-baseline.py path/to/vault.db --threads user --since 2026-11-15

`--threads` picks `chat_threads.thread_type` ('main' is the single chat; 'user' is the older
per-topic chats, a stand-in until the main chat has enough messages).

What it counts
  * bubbles: real exchanges (owner messages and HQ replies) against helper chatter (the driver
    posts, drive-on and session status lines HQ writes about its helpers), and how many visible
    items remain if chatter collapses to one row per run, per session per run, or per session.
  * the model ledger (`task_outcomes`, origin `chat`): calls, input tokens and cache share
    (`cache_read / input`, the same formula as `hq usage`), per call and per owner message.
"""
import argparse
import bisect
import collections
import datetime
import json
import re
import sqlite3
import statistics as st

# Lines HQ itself writes about helpers. Used only when a message has no structured meta.
CHATTER_PREFIX = (
    "**Session ", "HQ started driving", "**Drive switched off",
    "The session is blocked", "The session is idle",
)
ID_RE = re.compile(
    r"\bhs-[a-z0-9-]*[0-9a-f]{8,}\b|\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b"
)


def meta_of(raw):
    try:
        m = json.loads(raw) if raw else {}
        return m if isinstance(m, dict) else {}
    except ValueError:
        return {}


def kind_of(role, content, meta):
    """real | chatter | machine, for one message."""
    if role == "user":
        return "machine" if "source" in meta else "real"
    d = meta.get("driver")
    if isinstance(d, dict) and ("session_id" in d or "run_ids" in d or "guard" in d):
        return "chatter"
    if "kind" in meta or "session_id" in meta or "notice" in meta:
        return "chatter"
    if content.lstrip().startswith(CHATTER_PREFIX):
        return "chatter"
    return "real"


def session_of(meta):
    d = meta.get("driver")
    if isinstance(d, dict) and d.get("session_id"):
        return d["session_id"]
    return meta.get("session_id")


def q(xs, p):
    xs = sorted(xs)
    return xs[int(p * (len(xs) - 1))] if xs else None


def bubbles(c, ttype, since):
    rows = c.execute(
        "SELECT m.thread_id, m.role, m.content, m.created_at, m.meta FROM chat_messages m "
        "JOIN chat_threads t USING(thread_id) WHERE t.thread_type=? AND m.created_at>=? "
        "ORDER BY m.thread_id, m.created_at",
        (ttype, since),
    ).fetchall()
    print(f"messages: {len(rows)} in {len({r[0] for r in rows})} thread(s) since {since}")
    kinds = collections.Counter()
    chars = collections.defaultdict(list)
    footers = real_assistant = ids = 0
    runs = []  # (thread, sessions, [count]) for each stretch of consecutive chatter
    cur = None
    last_thread = None
    for tid, role, content, _ts, raw in rows:
        meta = meta_of(raw)
        k = kind_of(role, content, meta)
        kinds[(role, k)] += 1
        chars[k].append(len(content))
        if ID_RE.search(content):
            ids += 1
        if k == "real" and role == "assistant":
            real_assistant += 1
            if meta.get("tool_steps"):
                footers += 1
        if k == "chatter":
            if cur is None or tid != last_thread:
                cur = (tid, set(), [0])
                runs.append(cur)
            cur[1].add(session_of(meta) or f"?{len(runs)}")
            cur[2][0] += 1
        elif k == "real":
            cur = None
        last_thread = tid
    chatter = sum(v for (_r, k), v in kinds.items() if k == "chatter")
    real = sum(v for (_r, k), v in kinds.items() if k == "real")
    per_session_rows = sum(len(s) for _, s, _ in runs)
    all_sessions = set().union(*[s for _, s, _ in runs]) if runs else set()
    total = real + chatter
    print(f"bubbles (owner chat, machine asks excluded): {total}")
    if not total:
        return rows
    print(
        f"  real exchanges: {real} ({real / total:.1%})  "
        f"owner {kinds[('user', 'real')]}, assistant {real_assistant}"
    )
    print(f"  helper chatter: {chatter} ({chatter / total:.1%})")
    print(f"  machine asks (not shown as chat): {kinds[('user', 'machine')]}")
    for label, rows_after in (
        ("one row per run of consecutive chatter", real + len(runs)),
        ("one row per session per run", real + per_session_rows),
        (f"one live row per session, however far apart ({len(all_sessions)} sessions)", real + len(all_sessions)),
    ):
        print(f"  {label}: {rows_after} visible ({1 - rows_after / total:.1%} fewer)")
    if runs:
        n = [r[2][0] for r in runs]
        print(f"  chatter per run: median {st.median(n)}, p90 {q(n, .9)}, max {max(n)}")
    for k in ("real", "chatter"):
        if chars[k]:
            print(
                f"  {k} bubble chars: median {st.median(chars[k]):.0f}, "
                f"p90 {q(chars[k], .9)}, total {sum(chars[k])}"
            )
    if real_assistant:
        print(f"  real assistant bubbles with a tool-steps footer: {footers} ({footers / real_assistant:.1%})")
    print(f"  bubbles with a long session or message id in prose: {ids} ({ids / total:.1%})")
    return rows


def ledger(c, ttype, since):
    t0 = int(
        datetime.datetime.fromisoformat(since).replace(tzinfo=datetime.timezone.utc).timestamp()
    )
    calls = c.execute(
        "SELECT session_id, recorded_at, input_tokens, output_tokens, cache_read_tokens, cost_usd "
        "FROM task_outcomes WHERE origin='chat' AND recorded_at>=? ORDER BY recorded_at",
        (t0,),
    ).fetchall()
    if not calls:
        print("ledger: no chat calls in range")
        return
    inp_all = sum(r[2] or 0 for r in calls)
    cr_all = sum(r[4] or 0 for r in calls)
    print(
        f"ledger, origin=chat: {len(calls)} calls, avg input {inp_all / len(calls):.0f}, "
        f"avg output {sum(r[3] or 0 for r in calls) / len(calls):.0f}, "
        f"cache share {cr_all / inp_all:.1%} (cache_read / input), "
        f"cost ${sum(r[5] or 0 for r in calls):.2f}"
    )
    # A turn is the model calls that follow one owner message, up to the next one (15 minutes at
    # most). The ledger's session_id is not the thread id, so match on time alone: one owner.
    users = c.execute(
        "SELECT m.created_at FROM chat_messages m JOIN chat_threads t USING(thread_id) "
        "WHERE t.thread_type=? AND m.role='user' AND m.created_at>=? ORDER BY m.created_at",
        (ttype, since),
    ).fetchall()
    starts = [
        datetime.datetime.fromisoformat(u[0][:19]).replace(tzinfo=datetime.timezone.utc).timestamp()
        for u in users
    ]
    groups = collections.defaultdict(list)
    for r in calls:
        i = bisect.bisect_right(starts, r[1] + 2) - 1
        if i >= 0 and r[1] - starts[i] <= 900:
            groups[i].append(r)
    per_turn = [
        (len(g), sum(x[2] or 0 for x in g), sum(x[4] or 0 for x in g)) for g in groups.values()
    ]
    if not per_turn:
        print("turns: none could be matched to ledger calls")
        return
    n = [t[0] for t in per_turn]
    inp = [t[1] for t in per_turn]
    share = [t[2] / t[1] for t in per_turn if t[1]]
    print(f"turns matched to calls: {len(per_turn)} of {len(starts)} owner messages")
    print(f"  model calls per turn: median {st.median(n)}, p90 {q(n, .9)}")
    print(f"  input tokens per turn: median {st.median(inp):.0f}, p90 {q(inp, .9)}")
    print(
        f"  cache share per turn: median {st.median(share):.1%}, "
        f"p10 {q(share, .1):.1%}, p90 {q(share, .9):.1%}"
    )


if __name__ == "__main__":
    a = argparse.ArgumentParser()
    a.add_argument("db")
    a.add_argument("--threads", default="main")
    a.add_argument("--since", default="2020-01-01")
    a = a.parse_args()
    conn = sqlite3.connect(f"file:{a.db}?mode=ro", uri=True)
    bubbles(conn, a.threads, a.since)
    ledger(conn, a.threads, a.since)
