#!/usr/bin/env python3
"""Run the task set against a throwaway HQ and score what happened.

Every task gets its own HOME, vault, computer host and web server, so nothing touches a real HQ and
no task sees another's history. See `scripts/score/README.md`.

Free check, no model (what HQ's own code offers for each ask, and how big the first request is):

    python3 scripts/score/score.py --hq target/debug/hq --scripted

Full score with a real model (this spends your key or plan):

    python3 scripts/score/score.py --hq target/debug/hq \\
        --kind openrouter --model <model> --key-env OPENROUTER_API_KEY
"""

import argparse
import datetime
import json
import os
import re
import shutil
import signal
import socket
import sqlite3
import subprocess
import sys
import threading
import time
import urllib.request
import zipfile
import zlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import measure  # noqa: E402

HERE = Path(__file__).resolve().parent
NUDGE_TEXT = "Go ahead and finish it."
# The tools that would give each ability, for the no-model check.
REACH_TOOLS = {
    "helpers": ["harness_session_spawn", "spawn_subagents", "split_work"],
    "computers": ["host_run", "host_overview", "host_list"],
    "devices": ["computer_screen", "phone_adb", "browser"],
    "canvas": ["canvas"],
    "self_test": ["e2e"],
    "documents": ["office_create", "vault_export"],
    "vault_write": ["vault_write_note", "vault_note"],
    "vault_read": ["vault_search", "vault_read"],
    "web": ["web_search"],
    "skills": ["skill_manage", "load_skill"],
    "reminders": ["remind_create"],
}


# ---------------------------------------------------------------- the scripted stand-in model


class Scripted(BaseHTTPRequestHandler):
    """Answers `ok` to everything and keeps the requests, so no tool ever runs."""

    protocol_version = "HTTP/1.1"
    requests: list = []

    def log_message(self, *args):
        pass

    def do_GET(self):
        self.reply(200, {"object": "list", "data": [{"id": "scripted", "object": "model"}]})

    def reply(self, code, body):
        data = json.dumps(body).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_POST(self):
        raw = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        try:
            body = json.loads(raw)
        except ValueError:
            return self.reply(400, {"error": "bad json"})
        self.requests.append({"bytes": len(raw), "body": body})
        base = {"id": "scripted", "created": int(time.time()), "model": "scripted"}
        usage = {"prompt_tokens": len(raw) // 4, "completion_tokens": 1, "total_tokens": len(raw) // 4 + 1}
        if not body.get("stream"):
            message = {"role": "assistant", "content": "ok"}
            choice = {"index": 0, "message": message, "finish_reason": "stop"}
            return self.reply(200, {**base, "object": "chat.completion", "choices": [choice], "usage": usage})
        chunk = {**base, "object": "chat.completion.chunk"}
        events = [
            {**chunk, "choices": [{"index": 0, "delta": {"role": "assistant", "content": "ok"}, "finish_reason": None}]},
            {**chunk, "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]},
            {**chunk, "choices": [], "usage": usage},
        ]
        data = "".join(f"data: {json.dumps(e)}\n\n" for e in events) + "data: [DONE]\n\n"
        data = data.encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def text_of(content):
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        return "".join(p.get("text", "") for p in content if isinstance(p, dict))
    return ""


def reachability(requests, ask, expect):
    """What the first chat request for `ask` offered: eager tools, and whether it named one."""
    first = next(
        (r for r in requests if any(ask[:60] in text_of(m.get("content")) for m in r["body"].get("messages", []))),
        None,
    )
    if first is None:
        return {"error": "the ask never reached the model"}
    body = first["body"]
    eager = [t.get("function", {}).get("name") for t in body.get("tools") or []]
    messages = body.get("messages", [])
    # What HQ added for this turn: the messages after its last reply, leaving out the standing
    # system prompt (it names many tools on every turn).
    last_reply = max((i for i, m in enumerate(messages) if m.get("role") == "assistant"), default=0)
    note = " ".join(text_of(m.get("content")) for m in messages[last_reply:] if m.get("role") == "user")
    note = note.replace(ask, "")
    wanted = [t for a in expect for t in REACH_TOOLS.get(a, [])]
    return {
        "request_bytes": first["bytes"],
        "eager_tools": len(eager),
        "tool_bytes": len(json.dumps(body.get("tools") or [])),
        "offered": sorted(set(wanted) & set(eager)),
        "hinted": sorted(t for t in wanted if re.search(rf"\b{t}\b", note)),
    }


# ---------------------------------------------------------------- one throwaway HQ


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def http(method, url, body=None):
    request = urllib.request.Request(url, method=method, data=json.dumps(body).encode() if body else None)
    request.add_header("Content-Type", "application/json")
    request.add_header("X-HQ-Client", "score")
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with opener.open(request, timeout=20) as response:
        return json.loads(response.read() or b"null")


def write_tree(root, files):
    for name, content in files.items():
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content)


def snapshot(*roots):
    return {p: (p.stat().st_mtime_ns, p.stat().st_size) for root in roots for p in root.rglob("*") if p.is_file()}


class Rig:
    def __init__(self, hq, root, task, config, env, timezone="UTC"):
        self.hq, self.root, self.timezone = str(hq), root, timezone
        self.home, self.vault, self.project = root / "home", root / "home" / "vault", root / "home" / "projects"
        shutil.rmtree(root, ignore_errors=True)
        (self.home / ".hq").mkdir(parents=True)
        (self.vault / "Notebooks").mkdir(parents=True)  # every real vault has it, and indexing wants it
        self.project.mkdir()
        write_tree(self.vault, task.get("vault", {}))
        write_tree(self.project, task.get("project", {}))
        self.port = free_port()
        # The server wants web files to start. Nothing here opens them, so a stub will do.
        (root / "web").mkdir()
        (root / "web" / "index.html").write_text("<!doctype html><title>score</title>")
        config = {**config, "vault_path": str(self.vault), "ws_port": self.port, "web_bind": "127.0.0.1"}
        config["web_static_dir"] = str(root / "web")
        config_path = self.home / ".hq" / "config.yaml"
        config_path.write_text(json.dumps(config, indent=2))  # JSON is valid YAML
        keep = ("PATH", "LANG", "TZ", "SSL_CERT_FILE", "HTTPS_PROXY", "HTTP_PROXY", "NO_PROXY")
        self.env = {k: os.environ[k] for k in keep if k in os.environ}
        self.env.update(env)
        self.env.update(HOME=str(self.home), HQ_CONFIG_PATH=str(config_path), HQ_VAULT_PATH=str(self.vault))
        self.env["NO_PROXY"] = "127.0.0.1,localhost," + self.env.get("NO_PROXY", "")
        self.base = f"http://127.0.0.1:{self.port}"
        self.processes = []

    def spawn(self, *args, log):
        handle = open(self.root / log, "ab")
        process = subprocess.Popen(
            [self.hq, *args], env=self.env, cwd=self.home, stdout=handle, stderr=handle, start_new_session=True
        )
        handle.close()
        self.processes.append(process)

    def index(self):
        """Search reads an index, which a real HQ already has for the notes it holds."""
        with open(self.root / "index.log", "ab") as log:
            run = subprocess.run(
                [self.hq, "reindex"], env=self.env, cwd=self.home, stdout=log, stderr=log, timeout=120, check=False
            )
        if run.returncode != 0:
            raise RuntimeError(f"HQ could not index the notes, see {self.root / 'index.log'}")

    def start(self):
        self.index()
        self.spawn("host", "serve", log="host.log")
        self.spawn(
            "web", "--no-open", "--supervised", "--port", str(self.port), "--bind", "127.0.0.1", log="web.log"
        )
        for _ in range(120):
            try:
                http("GET", f"{self.base}/health")
                # A real HQ knows the owner's time zone; without it a reminder cannot be set.
                http("PUT", f"{self.base}/api/prefs", {"key": "owner.timezone", "value": self.timezone})
                return
            except OSError:
                time.sleep(0.5)
        raise RuntimeError(f"HQ did not start, see {self.root / 'web.log'}")

    def stop(self):
        for process in self.processes:
            try:
                os.killpg(process.pid, signal.SIGTERM)
                process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                os.killpg(process.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass

    def approve_waiting(self, seen):
        """Allow every approval card, as a patient owner would, and remember each one."""
        try:
            items = http("GET", f"{self.base}/api/notifications").get("notifications", [])
        except (OSError, ValueError):
            return
        for item in items:
            if item.get("state") != "pending" or item["id"] in seen or not item.get("metadata", {}).get("approval"):
                continue
            seen[item["id"]] = item.get("title", "")
            try:
                http("POST", f"{self.base}/api/notifications/{item['id']}/action", {"action": "approve"})
            except OSError:
                pass

    def send(self, text, timeout, cards):
        chat = subprocess.Popen(
            [self.hq, "chat", "--server", self.base, "-p", text],
            env=self.env,
            cwd=self.home,
            stdout=subprocess.DEVNULL,
            stderr=open(self.root / "chat.log", "ab"),
            start_new_session=True,
        )
        deadline = time.time() + timeout
        while chat.poll() is None and time.time() < deadline:
            self.approve_waiting(cards)
            time.sleep(1)
        if chat.poll() is None:
            os.killpg(chat.pid, signal.SIGKILL)
            chat.wait()
            return False
        time.sleep(2)
        self.approve_waiting(cards)
        return chat.returncode == 0

    def database(self):
        con = sqlite3.connect(f"file:{self.vault / '_data' / 'vault.db'}?mode=ro", uri=True)
        con.row_factory = sqlite3.Row
        return con


# ---------------------------------------------------------------- did it finish


def expand_braces(glob):
    match = re.search(r"\{([^}]*)\}", glob)
    if not match:
        return [glob]
    return [glob[: match.start()] + option + glob[match.end() :] for option in match.group(1).split(",")]


def readable(path):
    """The words in a file, well enough to look for names and numbers in it."""
    suffix = path.suffix.lower()
    try:
        if suffix in (".xlsx", ".docx", ".pptx"):
            with zipfile.ZipFile(path) as archive:
                xml = " ".join(
                    archive.read(n).decode("utf-8", "replace") for n in archive.namelist() if n.endswith(".xml")
                )
            return re.sub(r"<[^>]+>", " ", xml)
        data = path.read_bytes()
        if suffix == ".pdf":
            parts = [data.decode("latin-1")]
            for stream in re.findall(rb"stream\r?\n(.*?)endstream", data, re.S):
                try:
                    parts.append(zlib.decompress(stream).decode("latin-1"))
                except zlib.error:
                    continue
            return " ".join(parts)
        return data.decode("utf-8", "replace")
    except (OSError, zipfile.BadZipFile):
        return ""


def contains(text, needles):
    return all(n.lower() in text.lower() for n in needles)


def new_files(rig, before):
    """Files HQ wrote or changed anywhere in its home, leaving out its own bookkeeping folders.

    HQ saves where it sees fit: the vault, the project, its workspace or the home folder itself."""
    out = []
    for path, stamp in snapshot(rig.home).items():
        parts = path.relative_to(rig.home).parts
        if before.get(path) == stamp or parts[0].startswith(".") or parts[0] == "Library" or "__pycache__" in parts:
            continue
        if path.is_relative_to(rig.vault) and path.relative_to(rig.vault).parts[0].startswith(("_data", "_system", ".")):
            continue
        out.append(path)
    return out


def check_one(check, reply, files, rig):
    kind = check["check"]
    if kind == "reply":
        return all(re.search(p, reply, re.I) for p in check["all"])
    if kind == "mentions":
        text = reply + " " + " ".join(readable(p) for p in files)
        return all(re.search(p, text, re.I) for p in check["all"])
    if kind == "file":
        wanted = expand_braces(check["glob"])
        matching = [p for p in files if any(p.match(g.removeprefix("**/")) for g in wanted)]
        # PDF text is drawn as glyph numbers, so words are only looked for in other kinds.
        return any(p.suffix == ".pdf" or contains(readable(p), check.get("contains", [])) for p in matching)
    if kind == "changed":
        path = rig.home / check["path"]
        if path not in files:
            return False
        text = readable(path)
        return contains(text, check.get("contains", [])) and not any(re.search(p, text) for p in check["lacks"])
    if kind == "command":
        run = subprocess.run(
            check["cmd"], cwd=rig.project / check["cwd"], capture_output=True, timeout=60, check=False
        )
        return run.returncode == 0
    if kind == "reminder":
        con = rig.database()
        rows = con.execute("SELECT due_at, tz FROM reminders WHERE status='active'").fetchall()
        con.close()
        for row in rows:
            try:
                from zoneinfo import ZoneInfo

                due = datetime.datetime.fromtimestamp(row["due_at"], ZoneInfo(row["tz"]))
            except (KeyError, ValueError):
                due = datetime.datetime.fromtimestamp(row["due_at"], datetime.timezone.utc)
            if due.strftime("%A") == check["weekday"] and due.hour == check["hour"]:
                return True
        return False
    raise ValueError(f"unknown check {kind!r}")


# ---------------------------------------------------------------- scoring one task


def collect(rig):
    con = rig.database()
    messages = [
        dict(r)
        for r in con.execute("SELECT message_id, role, content, created_at, meta FROM chat_messages ORDER BY created_at")
    ]
    ledger = con.execute(
        "SELECT COUNT(*) calls, COALESCE(SUM(input_tokens),0) input, COALESCE(SUM(cache_read_tokens),0) cached, "
        "COALESCE(SUM(output_tokens),0) output FROM task_outcomes"
    ).fetchone()
    asks = con.execute("SELECT COUNT(*) n FROM owner_asks").fetchone()["n"]
    con.close()
    return messages, dict(ledger), asks


def run_task(task, args, config, env):
    rig = Rig(args.hq, args.work / task["id"], task, config, env, args.timezone)
    ask = task["ask"].replace("{project}", str(rig.project))
    result = {"id": task["id"], "kind": task["kind"]}
    cards, nudges, started = {}, 0, time.time()
    try:
        rig.start()
        before = snapshot(rig.home)
        Scripted.requests.clear()
        answered = rig.send(ask, args.timeout, cards)
        if args.scripted:
            result["reach"] = reachability(Scripted.requests, ask, task["expect"])
            result["answered"] = answered
            return result
        while True:
            messages, ledger, asks = collect(rig)
            reply = "\n".join(m["content"] for m in messages if m["role"] == "assistant")
            files = new_files(rig, before)
            # A task with no checks (nothing here could finish it) is not judged.
            checks = task["finished"]
            done = all(check_one(c, reply, files, rig) for c in checks) if checks else None
            if done is not False or nudges >= args.nudges:
                break
            nudges += 1
            rig.send(NUDGE_TEXT, args.timeout, cards)
        stats = [measure.turn_stats(t) for t in measure.turns(messages)]
        tools = [name for s in stats for name in s["tools"]]
        abilities = measure.abilities_of(tools)
        result.update(
            finished=done,
            reached=any(a in abilities for a in task["expect"]) if task["expect"] else None,
            abilities=abilities,
            tools=tools,
            parallel=any(s["parallel"] for s in stats),
            model_calls=ledger["calls"],
            input_tokens=ledger["input"],
            cached_tokens=ledger["cached"],
            output_tokens=ledger["output"],
            cards=len(cards),
            card_titles=sorted(cards.values()),
            owner_asks=asks,
            nudges=nudges,
            needed_owner=len(cards) + asks + nudges,
            seconds=round(time.time() - started),
        )
    except (RuntimeError, OSError, sqlite3.Error, subprocess.SubprocessError) as error:
        result["error"] = str(error)
    finally:
        rig.stop()
    return result


def report(results, scripted, label):
    lines = [f"# {label}", ""]
    ok = [r for r in results if "error" not in r]
    if scripted:
        lines += [
            "No model: what HQ's own code puts in front of the model for each ask.",
            "",
            "| task | first request, KB | tools sent | expected tool sent | expected tool named for this turn |",
            "|---|---|---|---|---|",
        ]
        for r in ok:
            reach = r["reach"]
            if "error" in reach:
                lines.append(f"| {r['id']} | {reach['error']} | | | |")
                continue
            lines.append(
                f"| {r['id']} | {reach['request_bytes'] / 1024:.1f} | {reach['eager_tools']} | "
                f"{', '.join(reach['offered']) or 'no'} | {', '.join(reach['hinted']) or 'no'} |"
            )
    else:
        wanted = [r for r in ok if r["reached"] is not None]
        judged = [r for r in ok if r["finished"] is not None]
        lines += [
            f"Finished {sum(r['finished'] for r in judged)} of {len(judged)}. Reached for the expected ability on its own "
            f"{sum(r['reached'] for r in wanted)} of {len(wanted)}. Model calls {sum(r['model_calls'] for r in ok)}, "
            f"input tokens {sum(r['input_tokens'] for r in ok):,}, output tokens "
            f"{sum(r['output_tokens'] for r in ok):,}. Needed the owner {sum(r['needed_owner'] for r in ok)} times.",
            "",
            "| task | finished | reached | abilities used | calls | input tokens | cards | asks | nudges | s |",
            "|---|---|---|---|---|---|---|---|---|---|",
        ]
        for r in ok:
            lines.append(
                f"| {r['id']} | { {True: 'yes', False: 'NO', None: '-'}[r['finished']] } | "
                f"{ {True: 'yes', False: 'NO', None: '-'}[r['reached']] } | {', '.join(sorted(r['abilities'])) or '-'} | "
                f"{r['model_calls']} | {r['input_tokens']:,} | {r['cards']} | {r['owner_asks']} | "
                f"{r['nudges']} | {r['seconds']} |"
            )
    for r in results:
        if "error" in r:
            lines.append(f"\n{r['id']} did not run: {r['error']}")
    return "\n".join(lines) + "\n"


def model_config(args, port):
    """The model part of the config, and the environment it needs."""
    if args.scripted:
        entry = {"kind": "openai-compatible", "endpoint": f"http://127.0.0.1:{port}/v1", "model": "scripted"}
        entry["credential_env"] = "HQ_SCORE_KEY"
        env = {"HQ_SCORE_KEY": "not-a-key"}
    else:
        if not args.kind or not args.model:
            sys.exit("a real run needs --kind and --model (or use --scripted)")
        entry = {"kind": args.kind, "model": args.model, "wire": args.wire}
        env = {}
        if args.endpoint:
            entry["endpoint"] = args.endpoint
        if args.key_env:
            if not os.environ.get(args.key_env):
                sys.exit(f"{args.key_env} is not set")
            entry["credential_env"] = args.key_env
            env[args.key_env] = os.environ[args.key_env]
    entry["name"] = "scored"
    config = {
        "profile": args.profile,
        "default_model": entry["model"],
        "backends": {"version": 1, "primary": "scored", "backends": [entry]},
    }
    return config, env


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--hq", type=Path, default=Path("target/debug/hq"))
    parser.add_argument("--tasks", type=Path, action="append", help="task files (default: tasks.json here)")
    parser.add_argument("--only", help="comma separated task ids")
    # Outside /tmp: the host refuses to start a helper in a folder under it.
    parser.add_argument("--work", type=Path, default=Path.home() / ".cache" / "hq-score")
    parser.add_argument("--out", type=Path, help="folder for results.json and results.md (default: --work)")
    parser.add_argument("--label", default="HQ task score")
    parser.add_argument("--timezone", default="UTC", help="the zone the reminders are meant in")
    parser.add_argument("--profile", choices=["mobile", "full"], default="mobile")
    parser.add_argument("--scripted", action="store_true", help="no model: the free reachability check")
    parser.add_argument("--kind", help="backend kind, such as openrouter or openai-compatible")
    parser.add_argument("--model")
    parser.add_argument("--endpoint")
    parser.add_argument("--key-env", help="environment variable that holds the key")
    parser.add_argument("--wire", choices=["chat_completions", "responses"], default="chat_completions")
    parser.add_argument("--nudges", type=int, default=1, help="'go ahead' messages allowed per task")
    parser.add_argument("--timeout", type=int, default=600, help="seconds per message")
    parser.add_argument("--no-web", action="store_true", help="leave out tasks that need the internet")
    args = parser.parse_args(argv)

    args.hq = args.hq.resolve()
    if not args.hq.is_file():
        sys.exit(f"no hq binary at {args.hq}; build one with `cargo build -p hq-cli`")
    tasks = [t for f in (args.tasks or [HERE / "tasks.json"]) for t in json.loads(f.read_text())["tasks"]]
    if args.only:
        picked = set(args.only.split(","))
        unknown = picked - {t["id"] for t in tasks}
        if unknown:
            sys.exit(f"no such task: {', '.join(sorted(unknown))}")
        tasks = [t for t in tasks if t["id"] in picked]
    if args.no_web:
        tasks = [t for t in tasks if t.get("needs") != "web"]

    port = None
    if args.scripted:
        server = ThreadingHTTPServer(("127.0.0.1", 0), Scripted)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        port = server.server_address[1]
    config, env = model_config(args, port)

    args.work = args.work.resolve()
    out = (args.out or args.work).resolve()
    out.mkdir(parents=True, exist_ok=True)
    results = []
    for task in tasks:
        print(f"{task['id']} ...", file=sys.stderr, flush=True)
        results.append(run_task(task, args, config, env))
        (out / "results.json").write_text(json.dumps(results, indent=2))
    text = report(results, args.scripted, args.label)
    (out / "results.md").write_text(text)
    print(text)
    return 1 if any("error" in r for r in results) else 0


if __name__ == "__main__":
    sys.exit(main())
