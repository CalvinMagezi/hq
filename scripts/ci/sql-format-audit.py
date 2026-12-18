#!/usr/bin/env python3
"""SQL built by string formatting: every such site is either provably a constant, or reviewed.

Usage: python3 -I scripts/ci/sql-format-audit.py [--root DIR] [--list]

The rule HQ follows is that a value never goes into SQL text: values are bound parameters (`?1`,
`params![..]`). Text that is built at run time is allowed only for the parts SQL cannot bind,
which are column lists, table names, `IN (?, ?, ?)` marker lists, a sort order or a number the
code computed itself. This script finds every `format!`, `write!` and `writeln!` call in
production Rust code under `crates/*/src` whose text looks like SQL, plus every `sql.push_str(x)`
(any string named like SQL text) whose argument is not a literal, and sorts each interpolated piece
into one of two kinds:

  constant   an ALL_CAPS `const` or `static` (`COLS`, `store::COLUMNS`), a bare integer, or a call
             to one of the small helpers listed in SAFE_HELPERS below, which build only marker
             lists or fixed fragments. These pass with no entry anywhere.
  other      anything else: a local variable, a method call, an expression.

A site with an `other` piece fails the run unless `scripts/ci/sql-format-allow.toml` lists it. An
entry names the file, a fingerprint of the call text (so editing the call asks for a fresh review)
and a `kind` plus a `reason` a person wrote after reading the code:

  integer     the piece is a number the code made (a clamped limit or offset)
  identifier  the piece is a column or table name chosen from a closed list in the code, never
              taken from a caller's text
  fragment    the piece is a SQL fragment built from literals and `?N` markers, with every value
              bound
  not-sql     the call is not SQL (prose or markup that happens to contain a SQL word)

The list can only get shorter in meaning, never wrong: an entry whose call no longer exists fails
(delete it), a changed call fails (review it again), and a call that interpolates a value belongs
nowhere on the list: bind it instead. `--list` prints every site with its fingerprint.

Production code means outside `#[cfg(test)]` items, `tests.rs`, `*_tests.rs` and `tests/` folders,
the same cut the file-size ratchet uses. Standard library only (tomllib, Python 3.11+).
"""
import hashlib
import importlib.util
import os
import re
import sys
import tomllib

sys.dont_write_bytecode = True  # file-size.py is imported below; leave no .pyc beside it

KINDS = {"integer", "identifier", "fragment", "not-sql"}

# Helpers that return a fixed or marker-only fragment. Each one was read; adding a name here is a
# review decision, like an allow-list entry.
SAFE_HELPERS = {
    "placeholders",   # `?N, ?N+1, ...` for a list of `n` values
    "marks",          # `?, ?, ?` for `n` values
}

SQL = re.compile(
    r"\bselect\b.+\bfrom\b|\binsert\s+(or\s+\w+\s+)?into\b|\bupdate\s+\S+\s+set\b|"
    r"\bdelete\s+from\b|\bpragma\s+\w|\balter\s+table\b|"
    r"\bcreate\s+(virtual\s+|unique\s+)?(table|index|trigger|view)\b|"
    r"\bdrop\s+(table|index|trigger|view)\b|\breplace\s+into\b|\bwhere\b[^\n]*[=<>?]|"
    r"\border\s+by\b|\bgroup\s+by\b|\bvacuum\b",
    re.I | re.S,
)
MACRO = re.compile(r"\b(format|write|writeln)!\s*\(")
# `sql.push_str(x)`, `where_clause.push_str(x)`: appending to a string that is named like SQL text.
PUSH = re.compile(r"\b\w*(?:sql|query|clause|cond)\w*\.push_str\(", re.I)
CONST_PATH = re.compile(r"^&?(?:[A-Za-z_][A-Za-z0-9_]*::)*[A-Z][A-Z0-9_]*$")
CALL = re.compile(r"^(?:[A-Za-z_][A-Za-z0-9_]*::)*([a-z_][a-z0-9_]*)\(")
HERE = os.path.dirname(os.path.abspath(__file__))


def load_file_size():
    spec = importlib.util.spec_from_file_location("file_size", os.path.join(HERE, "file-size.py"))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def code_mask(text):
    """For each char: True when it is code, False inside a comment, string or char literal."""
    n = len(text)
    mask = [True] * n
    i = 0
    ident = lambda c: c.isalnum() or c == "_"
    while i < n:
        c, two = text[i], text[i:i + 2]
        if two == "//":
            j = text.find("\n", i)
            j = n if j < 0 else j
            for k in range(i, j):
                mask[k] = False
            i = j
        elif two == "/*":
            level, j = 1, i + 2
            while j < n and level:
                if text[j:j + 2] == "/*":
                    level, j = level + 1, j + 2
                elif text[j:j + 2] == "*/":
                    level, j = level - 1, j + 2
                else:
                    j += 1
            for k in range(i, j):
                mask[k] = False
            i = j
        elif c == '"':
            j = i + 1
            while j < n and text[j] != '"':
                j += 2 if text[j] == "\\" else 1
            j = min(j + 1, n)
            for k in range(i, j):
                mask[k] = False
            i = j
        elif c == "r" and (i == 0 or not ident(text[i - 1])) and re.match(r'r#*"', text[i:i + 12]):
            m = re.match(r'r(#*)"', text[i:i + 12])
            end = '"' + m.group(1)
            k = text.find(end, i + len(m.group(0)))
            j = n if k < 0 else k + len(end)
            for k in range(i, j):
                mask[k] = False
            i = j
        elif c == "'":
            if text[i + 1:i + 2] == "\\":
                j = text.find("'", i + 3)
                j = n if j < 0 else j + 1
                for k in range(i, j):
                    mask[k] = False
                i = j
            elif text[i + 2:i + 3] == "'":
                for k in range(i, i + 3):
                    mask[k] = False
                i += 3
            else:
                i += 1
        else:
            i += 1
    return mask


def call_body(text, start):
    """The text between the parens of a call whose `(` is just before `start`, string aware."""
    n, depth, i = len(text), 1, start
    mask = code_mask(text[start:min(n, start + 20000)])
    while i < n and depth:
        k = i - start
        if k < len(mask) and mask[k]:
            if text[i] in "([{":
                depth += 1
            elif text[i] in ")]}":
                depth -= 1
        i += 1
    return text[start:i - 1]


def split_top(s):
    """Split on commas that sit outside brackets and strings."""
    mask = code_mask(s)
    parts, depth, cur = [], 0, 0
    for i, ch in enumerate(s):
        if not mask[i]:
            continue
        if ch in "([{":
            depth += 1
        elif ch in ")]}":
            depth -= 1
        elif ch == "," and depth == 0:
            parts.append(s[cur:i])
            cur = i + 1
    parts.append(s[cur:])
    return [p.strip() for p in parts if p.strip()]


def first_literal(args):
    """(literal text, remaining args) when the first arg of a format call is a string."""
    if not args:
        return None, []
    m = re.match(r'^r(#*)"(.*)"\1$', args[0], re.S) or re.match(r'^()"(.*)"$', args[0], re.S)
    if m:
        return m.group(2), args[1:]
    return None, args


def pieces(literal, rest):
    """The Rust expression behind every `{..}` in a format string."""
    named = {}
    positional = []
    for a in rest:
        m = re.match(r"^([a-z_][a-z0-9_]*)\s*=\s*(.+)$", a, re.S)
        if m and not a.startswith("=="):
            named[m.group(1)] = m.group(2).strip()
        else:
            positional.append(a)
    out, nxt = [], 0
    for ph in re.findall(r"\{([^{}]*)\}", literal.replace("{{", "").replace("}}", "")):
        name = ph.split(":")[0].strip()
        if name == "":
            out.append(positional[nxt] if nxt < len(positional) else "?")
            nxt += 1
        elif name.isdigit():
            idx = int(name)
            out.append(positional[idx] if idx < len(positional) else "?")
        elif name in named:
            out.append(named[name])
        else:
            out.append(name)  # an inline `{local}`
    return out


def is_constant(expr):
    e = expr.strip()
    if CONST_PATH.match(e) or re.fullmatch(r"\d+", e):
        return True
    m = CALL.match(e)
    return bool(m and m.group(1) in SAFE_HELPERS)


def sites(root):
    fs = load_file_size()
    for rel in fs.rust_files(root):
        text = open(os.path.join(root, rel), encoding="utf-8", errors="replace").read()
        _, test_lines = fs.scan(text)
        mask = code_mask(text)
        for m in MACRO.finditer(text):
            if not mask[m.start()]:
                continue
            line = text.count("\n", 0, m.start())
            if line in test_lines:
                continue
            body = call_body(text, m.end())
            args = split_top(body)
            if m.group(1) != "format":
                args = args[1:]  # write!(buf, "...", ...)
            literal, rest = first_literal(args)
            if literal is None or not SQL.search(literal):
                continue
            others = [p for p in pieces(literal, rest) if not is_constant(p)]
            norm = " ".join(body.split())
            yield {
                "file": rel,
                "line": line + 1,
                "id": hashlib.sha256(norm.encode()).hexdigest()[:12],
                "text": norm,
                "others": others,
            }
        for m in PUSH.finditer(text):
            if not mask[m.start()]:
                continue
            line = text.count("\n", 0, m.start())
            if line in test_lines:
                continue
            body = call_body(text, m.end()).strip()
            if re.match(r'^r#*"|^"', body) or CONST_PATH.match(body):
                continue
            norm = " ".join((m.group(0) + body).split())
            yield {
                "file": rel,
                "line": line + 1,
                "id": hashlib.sha256(norm.encode()).hexdigest()[:12],
                "text": norm,
                "others": [body],
            }


def load_allow(root):
    path = os.path.join(root, "scripts", "ci", "sql-format-allow.toml")
    if not os.path.exists(path):
        return []
    with open(path, "rb") as f:
        return tomllib.load(f).get("allow", [])


def check(found, allow):
    problems = []
    listed = {}
    for e in allow:
        key = (e.get("file", ""), e.get("id", ""))
        if e.get("kind") not in KINDS:
            problems.append(f"allow entry {key}: kind must be one of {sorted(KINDS)}")
        if len(str(e.get("reason", "")).strip()) < 12:
            problems.append(f"allow entry {key}: a reason a person wrote is required")
        if key in listed:
            problems.append(f"allow entry {key}: listed twice")
        listed[key] = e
    seen = set()
    for s in found:
        key = (s["file"], s["id"])
        seen.add(key)
        if s["others"] and key not in listed:
            problems.append(
                f"{s['file']}:{s['line']}: SQL text built with {', '.join(s['others'])}\n"
                f"    bind values as parameters. If the piece is a column list, a table name or a "
                f"number the code made, review it and add\n"
                f"    [[allow]] file = \"{s['file']}\" id = \"{s['id']}\" kind = ... reason = ...\n"
                f"    to scripts/ci/sql-format-allow.toml"
            )
        elif not s["others"] and key in listed:
            problems.append(f"allow entry {key}: the call is all constants now, delete the entry")
    for key in listed:
        if key not in seen:
            problems.append(
                f"allow entry {key}: no such call (it changed or went away); review the new one and update the id"
            )
    return problems


def main(argv):
    root = os.getcwd()
    show = False
    i = 1
    while i < len(argv):
        if argv[i] == "--root":
            root = argv[i + 1]
            i += 1
        elif argv[i] == "--list":
            show = True
        i += 1
    found = list(sites(root))
    if show:
        for s in found:
            tag = "other" if s["others"] else "const"
            print(f"{s['file']}:{s['line']}\t{s['id']}\t{tag}\t{' '.join('; '.join(s['others']).split())}")
        return 0
    problems = check(found, load_allow(root))
    if problems:
        print("SQL format audit failed:\n")
        for p in problems:
            print("  " + p)
        return 1
    reviewed = sum(1 for s in found if s["others"])
    print(f"SQL format audit: {len(found)} formatted SQL sites, {reviewed} reviewed by hand, rest constants only")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
