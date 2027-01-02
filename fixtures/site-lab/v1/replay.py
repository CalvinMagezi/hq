#!/usr/bin/env python3
"""Offline replay of the site-lab fixtures. Standard library only.

    python3 replay.py            check every sample against the expected outputs
    python3 replay.py --write    regenerate expected outputs and manifests (maintainers)

This is the test oracle for the fixtures, not a service to build on. Adapters live in the
repositories that own them and compare their results with the files under `expected/`.
See README.md for the rules it implements.
"""

import argparse
import difflib
import hashlib
import json
import re
import sys
from datetime import datetime, timedelta
from pathlib import Path
from zoneinfo import ZoneInfo

ROOT = Path(__file__).resolve().parent
RULES = "milk-register-rules/1"
PRODUCER = "fixtures/site-lab/v1"


class FixtureError(Exception):
    pass


def load(path):
    return json.loads((ROOT / path).read_text(encoding="utf-8"))


def canonical(value):
    """RFC 8785 for the values used here: ASCII keys and no floating point numbers."""
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode()


def digest(data):
    return "sha256:" + hashlib.sha256(data).hexdigest()


def pretty(value):
    return json.dumps(value, sort_keys=True, indent=2, ensure_ascii=False) + "\n"


# --- a small JSON Schema (2020-12) checker ---------------------------------------------------

KEYWORDS = {
    "$schema", "$id", "title", "description", "type", "const", "enum", "required", "properties",
    "additionalProperties", "items", "minimum", "maximum", "minLength", "pattern", "if", "then",
}
TYPES = {
    "object": lambda v: isinstance(v, dict),
    "array": lambda v: isinstance(v, list),
    "string": lambda v: isinstance(v, str),
    "integer": lambda v: isinstance(v, int) and not isinstance(v, bool),
    "boolean": lambda v: isinstance(v, bool),
    "null": lambda v: v is None,
}


def schema_errors(value, schema, where="$"):
    unknown = set(schema) - KEYWORDS
    if unknown:  # never ignore a rule silently
        raise FixtureError(f"schema keyword not supported here: {sorted(unknown)}")
    errors = []
    if "type" in schema:
        names = schema["type"] if isinstance(schema["type"], list) else [schema["type"]]
        if not any(TYPES[n](value) for n in names):
            return [f"{where}: not {' or '.join(names)}"]
    if "const" in schema and value != schema["const"]:
        errors.append(f"{where}: must be {schema['const']!r}")
    if "enum" in schema and value not in schema["enum"]:
        errors.append(f"{where}: not one of {schema['enum']}")
    if isinstance(value, str):
        if len(value) < schema.get("minLength", 0):
            errors.append(f"{where}: too short")
        if "pattern" in schema:
            # Python's `$` also matches before a final newline; JSON Schema's does not.
            if not re.search(re.sub(r"\$$", r"\\Z", schema["pattern"]), value):
                errors.append(f"{where}: does not match {schema['pattern']}")
    if TYPES["integer"](value):
        if value < schema.get("minimum", value):
            errors.append(f"{where}: below {schema['minimum']}")
        if value > schema.get("maximum", value):
            errors.append(f"{where}: above {schema['maximum']}")
    if isinstance(value, dict):
        properties = schema.get("properties", {})
        errors += [f"{where}: missing {k}" for k in schema.get("required", []) if k not in value]
        for key, item in value.items():
            if key in properties:
                errors += schema_errors(item, properties[key], f"{where}.{key}")
            elif schema.get("additionalProperties", True) is False:
                errors.append(f"{where}: unknown field {key}")
        if "if" in schema and not schema_errors(value, schema["if"], where):
            errors += schema_errors(value, schema.get("then", {}), where)
    if isinstance(value, list) and "items" in schema:
        for index, item in enumerate(value):
            errors += schema_errors(item, schema["items"], f"{where}[{index}]")
    return errors


def require_valid(value, schema_name, label):
    errors = schema_errors(value, load(f"schemas/{schema_name}.schema.json"))
    if errors:
        raise FixtureError(f"{label}: {'; '.join(errors)}")


# --- the farm register -----------------------------------------------------------------------


def parse_time(text):
    return datetime.fromisoformat(text.replace("Z", "+00:00"))


class Register:
    """One authoritative writer for one register. Nothing is ordered by a device clock."""

    def __init__(self, config):
        self.config = config
        self.schema = load("schemas/milk.v1.schema.json")
        self.seen = {}  # event_id -> {"digest", "receipt", "record"}
        self.accepted = {}
        self.pending = []
        self.receipts = []
        self.later = []
        self.held = []
        self.quarantined = []
        self.flags = {}

    def _answer(self, event_id, status, reason=None, first=None):
        # The epoch says which writer answered. A restored or replacement writer starts a new one.
        answer = {"receipt": f"rcpt-{self.config['writer_epoch']}-{len(self.receipts) + 1:03d}",
                  "received_at": self.now, "event_id": event_id, "status": status}
        if first:  # a resend gets the first receipt back, with the time it was first taken
            answer.update(receipt=first["receipt"], received_at=first["received_at"])
        if reason:
            answer["reason"] = reason
        self.receipts.append(answer)
        return answer

    def deliver(self, received_at, record):
        self.now = received_at  # the writer's own clock, kept apart from anything a device says
        event_id = record.get("event_id") if isinstance(record, dict) else None
        schema = record.get("schema") if isinstance(record, dict) else None
        major = re.fullmatch(r"site\.milk\.v([0-9]+)", schema) if isinstance(schema, str) else None
        if major and major.group(1) != "1":
            if not isinstance(event_id, str):
                return self._answer(None, "rejected", "invalid_record")
            # Kept as it came, exportable, never interpreted.
            return self._once(event_id, record) or self._hold(event_id, record, "unknown_major_version")
        if not major:
            return self._answer(event_id, "rejected", "unknown_schema")
        if schema_errors(record, self.schema):
            return self._answer(event_id, "rejected", "invalid_record")
        try:
            observed, recorded = parse_time(record["observed_at"]), parse_time(record["recorded_at"])
        except ValueError:
            return self._answer(event_id, "rejected", "invalid_record")
        if record["corrects"] == event_id:
            return self._answer(event_id, "rejected", "self_correction")
        if any(record[k] != self.config[k] for k in ("site_id", "register_id")):
            return self._answer(event_id, "rejected", "wrong_register")

        answered = self._once(event_id, record)
        if answered:
            return answered
        if record["operator_ref"] in self.config["removed_operators"]:
            # Held for whoever leads the site, never counted on the writer's own judgement.
            return self._hold(event_id, record, "operator_not_authorised")

        skew = timedelta(seconds=self.config["max_clock_skew_seconds"])
        if observed > recorded + skew or recorded > parse_time(received_at) + skew:
            self.flags[event_id] = ["clock_uncertain"]

        target = record["corrects"]
        if target is not None and target not in self.accepted:
            answer = self._answer(event_id, "pending", "missing_predecessor")
            self.pending.append(event_id)
        elif target is not None and self.accepted[target]["session_id"] != record["session_id"]:
            return self._answer(event_id, "rejected", "correction_changes_session")
        else:
            answer = self._answer(event_id, "accepted")
            self.accepted[event_id] = record
        self._remember(event_id, record, answer)
        self._drain()
        return answer

    def _once(self, event_id, record):
        """The answer for an ID already taken, or None when it is new."""
        first = self.seen.get(event_id)
        if first is None:
            return None
        if first["digest"] == digest(canonical(record)):
            return self._answer(event_id, "duplicate", first=first)
        answer = self._answer(event_id, "conflict", "id_reused_with_different_content")
        self.quarantined.append({"receipt": answer["receipt"], "record": record})
        return answer

    def _remember(self, event_id, record, answer):
        self.seen[event_id] = {"digest": digest(canonical(record)), "receipt": answer["receipt"],
                               "received_at": answer["received_at"], "record": record}

    def _hold(self, event_id, record, reason):
        answer = self._answer(event_id, "pending", reason)
        self.held.append(record)
        self._remember(event_id, record, answer)
        return answer

    def _drain(self):
        """Apply queued corrections whose predecessor has now arrived."""
        progressed = True
        while progressed:
            progressed = False
            for event_id in list(self.pending):
                record = self.seen[event_id]["record"]
                before = self.accepted.get(record["corrects"])
                if before is None:
                    continue
                self.pending.remove(event_id)
                progressed = True
                applied = {"receipt": self.seen[event_id]["receipt"], "event_id": event_id}
                if before["session_id"] == record["session_id"]:
                    self.accepted[event_id] = record
                    applied["status"] = "accepted"
                else:
                    applied.update(status="rejected", reason="correction_changes_session")
                self.later.append(applied)

    def event_flags(self):
        """Clock doubts. Worked out from what is held, so delivery order does not change them."""
        flags = dict(self.flags)
        skew = timedelta(seconds=self.config["max_clock_skew_seconds"])
        for event_id, record in self.accepted.items():
            before = self.accepted.get(record["corrects"])
            if before and parse_time(record["recorded_at"]) < parse_time(before["recorded_at"]) - skew:
                flags[event_id] = ["clock_uncertain"]
        return flags

    def _entry(self, root):
        children = {}
        for event_id, record in self.accepted.items():
            if record["corrects"] is not None:
                children.setdefault(record["corrects"], []).append(event_id)
        head, history = root, [root]
        while len(children.get(head, [])) == 1:
            head = children[head][0]
            history.append(head)
        competing = sorted(children.get(head, []))
        queue = list(competing)
        while queue:
            event_id = queue.pop()
            history.append(event_id)
            queue += children.get(event_id, [])
        entry = {
            "current": head,
            "quantity_ml": self.accepted[head]["quantity_ml"],
            "observed_at": self.accepted[head]["observed_at"],
            "disputed": bool(competing),
            "history": history[:1] + sorted(history[1:]),
        }
        if competing:
            entry["competing"] = competing
        return entry

    def days(self):
        zone = ZoneInfo(self.config["report_timezone"])
        expected = {e["session_id"]: e["day"] for e in self.config["expected_sessions"]}
        roots = sorted((k for k, r in self.accepted.items() if r["corrects"] is None))
        sessions = {}
        for root in roots:
            sessions.setdefault(self.accepted[root]["session_id"], []).append(root)
        reused = {q["record"]["event_id"] for q in self.quarantined}
        days = {}
        for session_id in sorted(set(sessions) | set(expected)):
            members = sessions.get(session_id, [])
            local = sorted({parse_time(self.accepted[r]["observed_at"]).astimezone(zone).date().isoformat()
                            for r in members})
            day = expected.get(session_id) or local[0]
            entries = [self._entry(root) for root in members]
            flags = []
            if members and session_id not in expected:
                flags.append("unexpected_session")
            if any(d != day for d in local):
                flags.append("day_mismatch")
            if not entries:
                status = "missing"
            elif reused & {event for entry in entries for event in entry["history"]}:
                status, flags = "review", flags + ["id_conflict"]
            elif self.config["one_total_per_session"] and len(entries) > 1:
                status, flags = "review", flags + ["multiple_entries"]
            elif any(entry["disputed"] for entry in entries):
                status = "disputed"
            else:
                status = "confirmed"
            session = {"status": status, "entries": entries, "flags": flags}
            if status == "confirmed":  # a number only when it is safe to add up; 0 is a number
                session["total_ml"] = sum(e["quantity_ml"] for e in entries)
            days.setdefault(day, {})[session_id] = session
        report = {}
        for day, found in days.items():
            totals = [s["total_ml"] for s in found.values() if s["status"] == "confirmed"]
            wanted = [s for s, d in expected.items() if d == day]
            complete = None  # nothing declared for the day, so completeness is not known
            if wanted:
                complete = all(s["status"] == "confirmed" for s in found.values())
            report[day] = {"complete": complete, "sessions": found,
                           "confirmed_total_ml": sum(totals) if totals else None}
        return report


def run_case(case):
    register = Register(case["register"])
    for delivery in case["deliveries"]:
        register.deliver(delivery["received_at"], delivery["record"])
    days = register.days()
    return {
        "case": case["case"],
        "receipts": register.receipts,
        "applied_later": register.later,
        "still_pending": sorted(register.pending),
        "held_unprocessed": register.held,
        "quarantined": register.quarantined,
        "event_flags": register.event_flags(),
        "days": days,
        "derived": {
            "rule_version": RULES,
            "generated_at": case["as_of"],
            "scope": {k: case["register"][k] for k in ("site_id", "register_id")},
            "inputs": [{"event_id": k, "digest": register.seen[k]["digest"]}
                       for k in sorted(register.accepted)],
            "content_digest": digest(canonical(days)),
        },
    }


def check_farm_cases():
    outputs, results = {}, {}
    for path in sorted((ROOT / "farm/cases").glob("*.json")):
        case = json.loads(path.read_text(encoding="utf-8"))
        if case["case"] != path.stem:
            raise FixtureError(f"{path.name}: case name does not match the file name")
        result = results[path.stem] = run_case(case)
        # Totals worked out by hand, kept in the case itself, so the oracle cannot drift quietly.
        summary = {day: {"complete": d["complete"], "confirmed_total_ml": d["confirmed_total_ml"]}
                   for day, d in result["days"].items()}
        if summary != case["by_hand"]:
            raise FixtureError(f"{path.stem}: by hand {case['by_hand']}, replayed {summary}")
        other = case.get("same_state_as")
        if other:
            reference = results.get(other) or run_case(load(f"farm/cases/{other}.json"))
            if reference["days"] != result["days"]:
                raise FixtureError(f"{path.stem}: state differs from {other}")
        outputs[f"farm/expected/{path.name}"] = pretty(result)

    for sample in load("farm/invalid.json"):
        register = Register(load("farm/cases/golden-replay.json")["register"])
        answer = register.deliver(sample["received_at"], sample["record"])
        if (answer["status"], answer.get("reason")) != ("rejected", sample["reason"]):
            raise FixtureError(f"invalid sample {sample['name']}: got {answer}")
    return outputs


# --- the site samples ------------------------------------------------------------------------


def read_batch(path):
    lines = (ROOT / path).read_text(encoding="utf-8").splitlines()
    return [json.loads(line) for line in lines if line]


def world_view(site):
    """Applies the ekifo.ingest.v0 batches as far as these samples need: identity and retraction."""
    names, assertions, seen, deliveries = {}, {}, {}, []
    for path in site["deliveries"]:
        new = 0
        for record in read_batch(path):
            if record["schema"] != "ekifo.ingest.v0":
                raise FixtureError(f"{path}: unexpected schema")
            if record["content_hash"] != digest(canonical(record["payload"])):
                raise FixtureError(f"{path}: content_hash wrong for {record['record_key']}")
            identity = tuple(record[k] for k in ("source_id", "record_key", "record_rev", "record_part"))
            if identity in seen:
                if seen[identity] != record["content_hash"]:
                    raise FixtureError(f"{path}: record_conflict on {record['record_key']}")
                continue
            seen[identity] = record["content_hash"]
            new += 1
            structure, content = record["payload"]["structure"], record["payload"]["content"]
            if record["event_type"] == "entity.created":
                names[structure["entity_id"]] = content["name"]
            elif record["event_type"] == "assertion.retracted":
                assertions[structure["target_assertion_id"]]["retracted"] = content["reason"]
            elif record["event_type"] in ("observation.recorded", "component.set"):
                assertions[structure["assertion_id"]] = {**structure, "value": content["value"]}
        deliveries.append({"batch": path, "new_records": new})
    return names, assertions, deliveries


def current(assertions, entity, prop):
    held = [a for a in assertions.values() if a["entity_id"] == entity and a["property"] == prop]
    live = [a for a in held if "retracted" not in a and a["epistemic_kind"] in
            ("observed", "reported", "inferred")]
    if len({canonical(a["value"]) for a in live}) > 1:
        return {"state": "conflict", "inputs": sorted(a["assertion_id"] for a in live)}
    if live:
        return {"state": "known", "value": live[0]["value"], "unit": live[0]["unit"],
                "inputs": sorted(a["assertion_id"] for a in live)}
    return {"state": "withdrawn" if held else "unknown"}


def check_snapshots(site):
    """The sender's guard on whole snapshots, applied before anything reaches the world engine."""
    applied, outcomes, held = None, [], {}
    for delivery in site["snapshot_deliveries"]:
        records = read_batch(delivery["batch"])
        for record in records:
            if record["content_hash"] != digest(canonical(record["payload"])):
                raise FixtureError(f"{delivery['batch']}: content_hash wrong")
        batch_id = records[0]["batch"]["batch_id"]
        facts = [r["payload"] for r in records if r["event_type"] == "observation.recorded"]
        if applied and batch_id == applied["batch_id"]:
            answer = {"status": "duplicate"}
        elif applied and delivery["exported_at"] <= applied["exported_at"]:
            answer = {"status": "rejected", "reason": "stale_snapshot"}
        elif not facts or (applied and len(facts) < applied["records"]):
            answer = {"status": "pending", "reason": "smaller_snapshot_needs_review"}
        else:
            applied = {"batch_id": batch_id, "exported_at": delivery["exported_at"], "records": len(facts)}
            held = {f["structure"]["property"]: f["content"]["value"] for f in facts}
            answer = {"status": "accepted"}
        outcomes.append({"batch_id": batch_id, **answer})
    return {"outcomes": outcomes, "inventory": held}


def check_capabilities(at):
    live, expired = [], []
    for sample in load("site/capabilities.json"):
        require_valid(sample, "capability-core", sample.get("node_id", "capability"))
        (live if sample["advertised_at"] <= at < sample["expires_at"] else expired).append(sample["node_id"])
    return {"live": sorted(live), "expired": sorted(expired)}


def check_task_receipts():
    """A stale or cancelled worker cannot commit, and a repeated result attaches once."""
    token, cancelled, keys, out = 0, False, {}, []
    for event in load("site/task-receipts.json"):
        require_valid(event, "task-receipt.v1", "task receipt")
        if event["type"] == "claim":
            token = max(token, event["fencing_token"])
        elif event["type"] == "cancel":
            cancelled = True
        else:
            key = event["idempotency_key"]
            if key in keys:
                status = "duplicate" if keys[key] == event["artifact_digest"] else "conflict"
                answer = {"status": status}
            elif cancelled:
                answer = {"status": "rejected", "reason": "cancelled"}
            elif event["fencing_token"] < token:
                answer = {"status": "rejected", "reason": "stale_fencing_token"}
            else:
                keys[key] = event["artifact_digest"]
                answer = {"status": "accepted"}
            out.append({"idempotency_key": key, **answer})
    return out


def check_binding(names):
    binding = load("site/model-binding.json")
    require_valid(binding, "model-binding.v1", "model binding")
    stray = [n["entity_id"] for n in binding["nodes"] if n["entity_id"] not in (None, *names)]
    if stray:
        raise FixtureError(f"model binding names entities that were never declared: {stray}")
    return {"missing_bindings": [n["node_id"] for n in binding["nodes"] if n["entity_id"] is None]}


def check_bundles(at):
    bundle = load("site/bundle.json")
    require_valid(bundle["bundle"], "bundle.v1", "bundle")
    out = []
    for attempt in bundle["attempts"]:
        manifest = bundle["bundle"]
        received = {f["path"]: attempt.get("received_digests", {}).get(f["path"], f["digest"])
                    for f in manifest["files"] if f["path"] not in attempt.get("not_received", [])}
        if attempt["receiver"] != manifest["recipient"]:
            answer = {"status": "rejected", "reason": "wrong_recipient"}
        elif attempt["at"] >= manifest["grant_expires_at"]:
            answer = {"status": "rejected", "reason": "grant_expired"}
        elif len(received) < len(manifest["files"]):
            answer = {"status": "pending", "reason": "incomplete"}
        elif any(received[f["path"]] != f["digest"] for f in manifest["files"]):
            answer = {"status": "rejected", "reason": "digest_mismatch"}
        elif manifest["bundle_id"] in at:
            answer = {"status": "duplicate"}
        else:
            at.add(manifest["bundle_id"])
            answer = {"status": "accepted"}
        out.append({"attempt": attempt["name"], **answer})
    return out


def check_site():
    site = load("site/scenario.json")
    names, assertions, deliveries = world_view(site)
    ids = {name: entity for entity, name in names.items()}
    room = ids[site["room"]]
    dimensions = {p: current(assertions, room, p) for p in site["dimensions"]}
    layouts = {}
    for layout in site["layouts"]:
        entity = ids[layout]
        needs = sorted(a["value"] for a in assertions.values()
                       if a["entity_id"] == entity and a["property"].startswith("layout.needs."))
        blocked = [p for p in needs if dimensions[p]["state"] != "known"]
        layouts[layout] = {"approved": False, "blocked_by": blocked}
        if not blocked:
            width, length = dimensions["room.width"], dimensions["room.length"]
            layouts[layout]["floor_area_mm2"] = width["value"] * length["value"]
            layouts[layout]["inputs"] = sorted(width["inputs"] + length["inputs"])
    attachments = {"present": [], "missing": []}
    for a in assertions.values():
        if a["property"] != "artifact.sha256":
            continue
        name = names[a["entity_id"]]
        path = ROOT / "site/attachments" / name
        if not path.is_file():
            attachments["missing"].append(name)
        elif digest(path.read_bytes()) != a["value"]:
            raise FixtureError(f"attachment {name} does not match its digest")
        else:
            attachments["present"].append(name)
    result = {
        "deliveries": deliveries,
        "snapshots": check_snapshots(site),
        "dimensions": dimensions,
        "layouts": layouts,
        "attachments": {k: sorted(v) for k, v in attachments.items()},
        "capabilities": check_capabilities(site["as_of_unix"]),
        "task_receipts": check_task_receipts(),
        "model_binding": check_binding(names),
        "bundle": check_bundles(set()),
    }
    return {"site/expected.json": pretty(result)}


# --- manifests -------------------------------------------------------------------------------


def manifests():
    """Scope, schema version, producer, digest, size and dependencies for each kind of sample."""
    batches = [f"site/world/{p.name}" for p in sorted((ROOT / "site/world").glob("*.ndjson"))]
    batches += [f"site/snapshots/{p.name}" for p in sorted((ROOT / "site/snapshots").glob("*.ndjson"))]
    attachments = [f"site/attachments/{p.name}" for p in sorted((ROOT / "site/attachments").iterdir())]
    kinds = {
        "observations": ("ekifo.ingest.v0", batches, attachments),
        "capabilities": ("hq.capability.v1", ["site/capabilities.json"], ["schemas/capability-core.schema.json"]),
        "task-receipts": ("site.task_receipt.v1", ["site/task-receipts.json"], ["schemas/task-receipt.v1.schema.json"]),
        "model-bindings": ("site.model_binding.v1", ["site/model-binding.json"],
                           ["schemas/model-binding.v1.schema.json", batches[0]]),
        "distribution": ("site.bundle.v1", ["site/bundle.json"], ["schemas/bundle.v1.schema.json"]),
    }
    out = {}
    for name, (version, files, depends_on) in kinds.items():
        manifest = {
            "schema": "site.manifest.v1",
            "manifest": name,
            "scope": {"site_id": "lab-01"},
            "schema_version": version,
            "producer": PRODUCER,
            "files": [{"path": f, "digest": digest((ROOT / f).read_bytes()),
                       "size": (ROOT / f).stat().st_size} for f in files],
            "depends_on": depends_on,
        }
        require_valid(manifest, "manifest.v1", name)
        out[f"manifests/{name}.json"] = pretty(manifest)
    return out


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--write", action="store_true", help="regenerate expected outputs")
    args = parser.parse_args()
    try:
        outputs = {**check_farm_cases(), **check_site(), **manifests()}
    except FixtureError as error:
        print(f"FAIL {error}")
        return 1
    failed = 0
    # An expected file with no case behind it is a stale sample.
    for path in (ROOT / "farm/expected").glob("*.json"):
        if f"farm/expected/{path.name}" not in outputs:
            print(f"FAIL farm/expected/{path.name}: no such case")
            failed += 1
    for name, text in sorted(outputs.items()):
        path = ROOT / name
        if args.write:
            path.write_text(text, encoding="utf-8", newline="\n")
            continue
        found = path.read_text(encoding="utf-8") if path.is_file() else ""
        if found != text:
            failed += 1
            print(f"FAIL {name}")
            sys.stdout.writelines(difflib.unified_diff(
                found.splitlines(True), text.splitlines(True), "in the repo", "replayed"))
    if failed:
        return 1
    print(f"{'wrote' if args.write else 'ok'}: {len(outputs)} outputs")
    return 0


if __name__ == "__main__":
    sys.exit(main())
