#!/usr/bin/env python3
"""Check whether an HQ that serves a site keeps what it acknowledged.

It writes made-up observations through HQ's web API, keeps a ledger of the ones HQ said yes to,
and later reads them back. Run a fault between `write` and `verify`: a restart, a locked screen, a
pulled charger, a full disk. The runbook is docs/plans/phone-site-server.md.

    site-bench.py write  --ledger run.jsonl [--count 1000]
    site-bench.py verify --ledger run.jsonl
    site-bench.py replay --ledger run.jsonl
    site-bench.py facts  [--serial SERIAL]      # an Android phone over adb

The address is HQ_BENCH_URL or --url. The web token is HQ_BENCH_TOKEN or --token-file, never an
argument, so no other user of the machine can read it from the process list.

Point it at a phone or an HQ kept for testing. It creates real notes under Notebooks/Site-bench.
Needs only Python 3.9 or newer.
"""

import argparse
import hashlib
import json
import math
import os
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

FOLDER = "Notebooks/Site-bench"


def record(run: str, n: int) -> dict:
    """One made-up observation. Nothing here describes a real place or person."""
    return {
        "schema": "site-bench.v1",
        "event_id": f"{run}-{n:05d}",
        "source_seq": n,
        "quantity": 10000 + (n * 37) % 5000,
    }


def percentile(values: list, p: float) -> float:
    """Nearest-rank percentile."""
    if not values:
        return 0.0
    ordered = sorted(values)
    return ordered[max(0, math.ceil(p / 100 * len(ordered)) - 1)]


class Hq:
    def __init__(self, url: str, token: str, timeout: float = 30.0):
        self.url = url.rstrip("/")
        self.token = token
        self.timeout = timeout
        # No proxy from the environment: the HQ under test is on this machine or this network.
        self.opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    def call(self, method: str, path: str, body=None):
        """(status, parsed body). Status 0 means no answer at all."""
        data = None if body is None else json.dumps(body).encode()
        request = urllib.request.Request(self.url + path, data=data, method=method)
        request.add_header("Authorization", f"Bearer {self.token}")
        request.add_header("X-HQ-Client", "web")
        if data is not None:
            request.add_header("Content-Type", "application/json")
        try:
            with self.opener.open(request, timeout=self.timeout) as answer:
                return answer.status, json.loads(answer.read() or b"null")
        except urllib.error.HTTPError as e:
            return e.code, e.read().decode(errors="replace")[:300]
        except (urllib.error.URLError, OSError, ValueError) as e:
            return 0, str(e)[:300]

    def create(self, event_id: str, content: str):
        return self.call(
            "POST",
            "/api/note/create",
            {"folder": FOLDER, "title": event_id, "content": content, "client_id": event_id},
        )

    def read(self, path: str):
        return self.call("GET", "/api/note?path=" + urllib.parse.quote(path, safe=""))


def read_ledger(path: str) -> list:
    rows = []
    with open(path, encoding="utf-8") as f:
        for line in f:
            if line.strip():
                rows.append(json.loads(line))
    return rows


def digest(text: str) -> str:
    return hashlib.sha256(text.encode()).hexdigest()


def holds(body, content: str) -> bool:
    """Whether the note HQ returned still carries exactly what was sent."""
    text = body.get("content", "") if isinstance(body, dict) else ""
    return content in text


def cmd_write(hq: Hq, args) -> int:
    run = args.run or f"bench-{int(time.time())}"
    times, refused = [], []
    started = time.monotonic()
    # Appended and flushed per row, so a ledger survives the machine running this being stopped too.
    with open(args.ledger, "a", encoding="utf-8") as ledger:
        for n in range(1, args.count + 1):
            row = record(run, n)
            content = json.dumps(row, separators=(",", ":"))
            before = time.monotonic()
            status, body = hq.create(row["event_id"], content)
            took = (time.monotonic() - before) * 1000
            if status == 200 and isinstance(body, dict) and body.get("success"):
                times.append(took)
                ledger.write(
                    json.dumps({"event_id": row["event_id"], "path": body["path"], "content": content}) + "\n"
                )
                ledger.flush()
                os.fsync(ledger.fileno())
            else:
                refused.append({"event_id": row["event_id"], "status": status, "said": body})
                if len(refused) >= args.stop_after:
                    break
    report = {
        "command": "write",
        "run": run,
        "acknowledged": len(times),
        "not_acknowledged": len(refused),
        "first_refusals": refused[:3],
        "save_ms": {
            "p50": round(percentile(times, 50), 1),
            "p95": round(percentile(times, 95), 1),
            "max": round(max(times, default=0), 1),
        },
        "seconds": round(time.monotonic() - started, 1),
    }
    print(json.dumps(report, indent=2))
    return 1 if refused else 0


def cmd_verify(hq: Hq, args) -> int:
    rows = read_ledger(args.ledger)
    times, missing, changed, unread = [], [], [], []
    for row in rows:
        before = time.monotonic()
        status, body = hq.read(row["path"])
        times.append((time.monotonic() - before) * 1000)
        if status == 404:
            missing.append(row["event_id"])
        elif status != 200:
            unread.append({"event_id": row["event_id"], "status": status, "said": body})
        elif not holds(body, row["content"]):
            changed.append(row["event_id"])
    report = {
        "command": "verify",
        "acknowledged": len(rows),
        "intact": len(rows) - len(missing) - len(changed) - len(unread),
        "missing": missing[:20],
        "missing_count": len(missing),
        "changed": changed[:20],
        "changed_count": len(changed),
        "could_not_read": unread[:3],
        "could_not_read_count": len(unread),
        "read_ms": {"p50": round(percentile(times, 50), 1), "p95": round(percentile(times, 95), 1)},
    }
    print(json.dumps(report, indent=2))
    return 1 if missing or changed or unread or not rows else 0


def cmd_replay(hq: Hq, args) -> int:
    """Sends the first acknowledged records again: once unchanged, once with another quantity."""
    rows = read_ledger(args.ledger)[: args.count]
    same = {"returned_original": 0, "made_another": 0, "refused": 0}
    different = {"quietly_returned_original": 0, "made_another": 0, "refused": 0}
    for row in rows:
        status, body = hq.create(row["event_id"], row["content"])
        if status != 200:
            same["refused"] += 1
        elif body.get("path") == row["path"]:
            same["returned_original"] += 1
        else:
            same["made_another"] += 1
        altered = json.loads(row["content"])
        altered["quantity"] += 1
        status, body = hq.create(row["event_id"], json.dumps(altered, separators=(",", ":")))
        if status != 200:
            different["refused"] += 1
        elif body.get("path") == row["path"]:
            different["quietly_returned_original"] += 1
        else:
            different["made_another"] += 1
    print(json.dumps({"command": "replay", "sent": len(rows), "same_content": same, "different_content": different}, indent=2))
    return 1 if not rows or same["made_another"] or same["refused"] or different["made_another"] else 0


def adb(serial, *command) -> str:
    base = ["adb"] + (["-s", serial] if serial else [])
    try:
        out = subprocess.run(base + ["shell", *command], capture_output=True, text=True, timeout=60)
    except (OSError, subprocess.TimeoutExpired) as e:
        return f"unavailable: {e}"
    return out.stdout.strip() if out.returncode == 0 else f"unavailable: {out.stderr.strip()[:200]}"


def cmd_facts(args) -> int:
    """What the benchmark record needs about the phone. No serial number and no account is read."""
    app = args.app
    if adb(args.serial, "true").startswith("unavailable"):
        print("no phone answered adb", file=sys.stderr)
        return 1
    props = {
        "model": "ro.product.model",
        "android": "ro.build.version.release",
        "security_patch": "ro.build.version.security_patch",
        "build": "ro.build.display.id",
        "abi": "ro.product.cpu.abi",
    }
    facts = {name: adb(args.serial, "getprop", prop) for name, prop in props.items()}
    facts["storage"] = adb(args.serial, "df", "-h", "/data").splitlines()[-1:]
    wanted = ("level:", "status:", "temperature:", "AC powered:", "USB powered:")
    facts["battery"] = [l.strip() for l in adb(args.serial, "dumpsys", "battery").splitlines() if l.strip().startswith(wanted)]
    facts["memory_total"] = adb(args.serial, "head", "-1", "/proc/meminfo")
    facts["app_memory"] = [l.strip() for l in adb(args.serial, "dumpsys", "meminfo", app).splitlines() if "TOTAL" in l][:3]
    package = adb(args.serial, "dumpsys", "package", app)
    facts["app_version"] = [l.strip() for l in package.splitlines() if l.strip().startswith(("versionName", "versionCode"))][:2]
    exempt = adb(args.serial, "dumpsys", "deviceidle", "whitelist")
    facts["battery_unrestricted"] = any(app in line.split(",") for line in exempt.splitlines())
    print(json.dumps({"command": "facts", **facts}, indent=2))
    return 0


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("command", choices=["write", "verify", "replay", "facts"])
    parser.add_argument("--url", default=os.environ.get("HQ_BENCH_URL", "http://127.0.0.1:47480"))
    parser.add_argument("--token-file")
    parser.add_argument("--ledger", help="what HQ acknowledged, one JSON object a line")
    parser.add_argument("--count", type=int, help="write: records to send (1000). replay: records to resend (20)")
    parser.add_argument("--run", help="prefix for the event ids")
    parser.add_argument("--stop-after", type=int, default=20, help="write: give up after this many refusals")
    parser.add_argument("--serial", help="facts: the adb device")
    parser.add_argument("--app", default="online.agenthq.app", help="facts: the app id")
    args = parser.parse_args(argv)
    if args.command == "facts":
        return cmd_facts(args)
    if not args.ledger:
        parser.error("--ledger is required")
    token = os.environ.get("HQ_BENCH_TOKEN", "")
    if args.token_file:
        with open(args.token_file, encoding="utf-8") as f:
            token = f.read().strip()
    if not token:
        parser.error("set HQ_BENCH_TOKEN or --token-file")
    if args.count is None:
        args.count = 1000 if args.command == "write" else 20
    hq = Hq(args.url, token)
    return {"write": cmd_write, "verify": cmd_verify, "replay": cmd_replay}[args.command](hq, args)


if __name__ == "__main__":
    sys.exit(main())
