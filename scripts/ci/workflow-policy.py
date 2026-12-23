#!/usr/bin/env python3
"""Rules for the workflow files that actionlint and zizmor do not enforce.

Usage: python3 -I scripts/ci/workflow-policy.py [--dir .github/workflows]

actionlint finds mistakes and zizmor finds unsafe patterns (unpinned actions, template injection,
checkout credentials). This script pins the properties a public repository relies on, so a new
workflow cannot drop them without a test going red:

  permissions     every workflow declares a top-level `permissions:` that grants nothing but read.
                  A job that needs more asks for it on the job.
  pr-no-write     a workflow that runs on `pull_request` has no job-level write permission, and no
                  secret outside the reviewed list below. Fork pull requests run these.
  no-target       no `pull_request_target`: it runs with a write token on a fork's content.
  hosted          a workflow that runs on `pull_request` runs on GitHub-hosted runners only, never a
                  self-hosted one, which a stranger's pull request could otherwise reach.
  timeout         every job sets `timeout-minutes`, so a hung step cannot hold a runner for hours.
  secrets         a secret is read only in a job with an `environment:` (where protection rules can
                  sit) or in a job listed in SECRETS_WITHOUT_ENVIRONMENT, each with its reason.
  toolchain       every `RUST_TOOLCHAIN` in every workflow is the same version.
  tool-version    every tool installed with taiki-e/install-action names a version (`nextest@0.9.1`),
                  so a new release of a tool cannot break every pull request on its own.
  gate            every job of ci.yml is a need of `CI gate`, or is listed in NOT_IN_GATE with why.
  gate-cannot-lie no job of ci.yml sets `continue-on-error: true`.

Exit 0 when clean, 1 with one line per violation, 2 when the files cannot be read.
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

try:
    import yaml
except ImportError:  # pragma: no cover - the runner images and a normal dev machine have PyYAML
    print("workflow-policy: PyYAML is needed (pip install pyyaml)", file=sys.stderr)
    sys.exit(2)

# (workflow file, job id) -> why a secret is read without an `environment:`.
SECRETS_WITHOUT_ENVIRONMENT = {
    ("ci.yml", "personal-data-denylist"): "push to main only; the private denylist, read-only scan",
    ("personal-data-pr.yml", "scan"): "runs main's scan script on same-repo pull request files read as text",
}

# Jobs of ci.yml that `CI gate` does not wait for, and why.
NOT_IN_GATE = {
    "ci-gate": "it is the gate",
    "rust": "an aggregate of rust-lint and rust-test kept under its old check name",
    "rust-macos": "an aggregate of rust-macos-cross and rust-macos-native kept under its required check name",
    "pr-size": "a report, not a check",
    "personal-data-denylist": "push to main only; pull requests get the scan from personal-data-pr.yml, which the gate awaits",
}

GATE_JOB = "ci-gate"
FIXTURES = [False]  # set by --fixtures; the stale-list check below is for the real files
HOSTED = re.compile(r"^(ubuntu|macos|windows)-[\w.]+$")
SECRET_REF = re.compile(r"secrets\.([A-Za-z0-9_]+)")
TOOLCHAIN_LINE = re.compile(r"^\s*RUST_TOOLCHAIN:\s*[\"']?([^\"'\s#]+)", re.M)


def triggers(wf: dict) -> set[str]:
    # YAML 1.1 reads the bare key `on` as the boolean True.
    on = wf.get("on", wf.get(True))
    if isinstance(on, str):
        return {on}
    if isinstance(on, list):
        return set(on)
    if isinstance(on, dict):
        return set(on)
    return set()


def reads_only(perms) -> bool:
    if perms is None:
        return False
    if perms == {}:
        return True
    if isinstance(perms, str):
        return perms == "read-all"
    return isinstance(perms, dict) and all(v in ("read", "none") for v in perms.values())


def runner_labels(job: dict) -> list[str]:
    """The runs-on labels of a job, with `${{ matrix.runner }}` expanded from the matrix."""
    ro = job.get("runs-on")
    labels = ro if isinstance(ro, list) else [ro]
    out: list[str] = []
    for label in labels:
        if not isinstance(label, str):
            out.append(f"<{label!r}>")
        elif "${{" in label:
            m = re.fullmatch(r"\$\{\{\s*matrix\.(\w+)\s*\}\}", label.strip())
            matrix = (job.get("strategy") or {}).get("matrix") or {}
            if m:
                key = m.group(1)
                found = [i[key] for i in matrix.get("include", []) if isinstance(i, dict) and key in i]
                found += matrix.get(key, []) if isinstance(matrix.get(key), list) else []
                out.extend(found or [label])
            else:
                out.append(label)
        else:
            out.append(label)
    return out


def check_file(path: Path) -> list[str]:
    name = path.name
    text = path.read_text()
    wf = yaml.safe_load(text)
    problems: list[str] = []

    def bad(rule: str, where: str, msg: str) -> None:
        problems.append(f"{name}: {where}: [{rule}] {msg}")

    jobs = wf.get("jobs") or {}
    trig = triggers(wf)

    if "permissions" not in wf:
        bad("permissions", "workflow", "no top-level `permissions:` (add `permissions: {}` or `contents: read`)")
    elif not reads_only(wf["permissions"]):
        bad("permissions", "workflow", "the top-level `permissions:` grants more than read; grant it on the job")

    if "pull_request_target" in trig:
        bad("no-target", "workflow", "`pull_request_target` runs a fork's content with a write token")

    on_pr = "pull_request" in trig
    for jid, job in jobs.items():
        if not isinstance(job, dict):
            continue
        is_call = "uses" in job  # a reusable workflow call takes its runner and timeout from the callee
        if not is_call and "timeout-minutes" not in job:
            bad("timeout", jid, "no `timeout-minutes`")

        if on_pr:
            writes = [k for k, v in (job.get("permissions") or {}).items() if v == "write"] if isinstance(
                job.get("permissions"), dict
            ) else (["write-all"] if job.get("permissions") == "write-all" else [])
            if writes:
                bad("pr-no-write", jid, f"a pull_request workflow job holds write permission ({', '.join(writes)})")
            if not is_call:
                for label in runner_labels(job):
                    if not HOSTED.match(str(label)):
                        bad("hosted", jid, f"runner '{label}' is not GitHub-hosted, and a pull request can reach this workflow")

        # The text of one job, to find secrets in its steps and env.
        refs = {m for m in SECRET_REF.findall(repr(job)) if m != "GITHUB_TOKEN"}
        if refs and "environment" not in job and (name, jid) not in SECRETS_WITHOUT_ENVIRONMENT:
            bad(
                "secrets",
                jid,
                f"reads secret(s) {', '.join(sorted(refs))} with no `environment:`; add one, or list the job in "
                "SECRETS_WITHOUT_ENVIRONMENT with a reason",
            )
        if refs and on_pr and (name, jid) not in SECRETS_WITHOUT_ENVIRONMENT:
            bad("pr-no-write", jid, f"a pull_request workflow reads secret(s) {', '.join(sorted(refs))}")

        for step in job.get("steps") or []:
            use = str(step.get("uses", ""))
            if use.startswith("taiki-e/install-action@"):
                tool = str((step.get("with") or {}).get("tool", ""))
                for t in [x.strip() for x in tool.split(",") if x.strip()]:
                    if "@" not in t:
                        bad("tool-version", jid, f"install-action tool '{t}' has no version (write '{t}@<version>')")

        if name == "ci.yml" and job.get("continue-on-error") is True:
            bad("gate-cannot-lie", jid, "`continue-on-error: true` on a job lets a failure pass")

    if name == "ci.yml":
        gate = jobs.get(GATE_JOB)
        if gate is None:
            bad("gate", "workflow", f"no `{GATE_JOB}` job")
        else:
            needs = gate.get("needs") or []
            needs = [needs] if isinstance(needs, str) else needs
            for jid in jobs:
                if jid not in needs and jid not in NOT_IN_GATE:
                    bad("gate", jid, f"is not a need of `{GATE_JOB}`, so a failure here would not block a merge")
            for jid in NOT_IN_GATE:
                if jid not in jobs and not FIXTURES[0]:
                    bad("gate", jid, "is listed in NOT_IN_GATE but is not a job of ci.yml; update the list")

    return problems


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--dir", default=".github/workflows")
    # The two lists above describe this repository's workflows. The self-test runs small made-up
    # files, so it asks for them to be left out.
    ap.add_argument("--fixtures", action="store_true", help="test mode: ignore this repository's reviewed lists")
    args = ap.parse_args()
    if args.fixtures:
        SECRETS_WITHOUT_ENVIRONMENT.clear()
        NOT_IN_GATE.clear()
        NOT_IN_GATE[GATE_JOB] = "it is the gate"
        FIXTURES[0] = True
    d = Path(args.dir)
    files = sorted(list(d.glob("*.yml")) + list(d.glob("*.yaml")))
    if not files:
        print(f"workflow-policy: no workflow files in {d}", file=sys.stderr)
        return 2

    problems: list[str] = []
    toolchains: dict[str, set[str]] = {}
    for f in files:
        try:
            problems += check_file(f)
            for v in TOOLCHAIN_LINE.findall(f.read_text()):
                toolchains.setdefault(v, set()).add(f.name)
        except (OSError, yaml.YAMLError, AttributeError) as e:
            print(f"workflow-policy: cannot read {f}: {e}", file=sys.stderr)
            return 2

    if len(toolchains) > 1:
        detail = "; ".join(f"{v} in {', '.join(sorted(fs))}" for v, fs in sorted(toolchains.items()))
        problems.append(f"(all): [toolchain] more than one RUST_TOOLCHAIN: {detail}")

    for p in problems:
        print(p, file=sys.stderr)
    if problems:
        print(f"workflow-policy: {len(problems)} violation(s)", file=sys.stderr)
        return 1
    print(f"workflow-policy: {len(files)} workflow files follow the policy")
    return 0


if __name__ == "__main__":
    sys.exit(main())
