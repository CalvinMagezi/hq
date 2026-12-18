#!/usr/bin/env bash
# Tests sql-format-audit.py against throwaway trees, then against this repository. No network.
# Run: bash scripts/ci/sql-format-audit-test.sh
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT
fails=0

new_root() { root=$(mktemp -d -p "$t"); mkdir -p "$root/crates/demo/src" "$root/scripts/ci"; cp "$here/file-size.py" "$root/scripts/ci/"; }
run() { PYTHONDONTWRITEBYTECODE=1 python3 -I "$here/sql-format-audit.py" --root "$root" "$@"; }
ok() { if "$@" > "$t/out" 2>&1; then :; else echo "FAIL (should pass): $*" >&2; cat "$t/out" >&2; fails=$((fails + 1)); fi; }
no() { if "$@" > "$t/out" 2>&1; then echo "FAIL (should refuse): $*" >&2; fails=$((fails + 1)); fi; }
says() { grep -qF -- "$1" "$t/out" || { echo "FAIL: output lacks '$1'" >&2; cat "$t/out" >&2; fails=$((fails + 1)); }; }
src() { cat > "$root/crates/demo/src/db.rs"; }
allow() { cat > "$root/scripts/ci/sql-format-allow.toml"; }
# The fingerprint the audit prints for the only site in the tree.
site_id() { run --list | awk -F'\t' 'NR==1{print $2}'; }

# 1. Constants and marker helpers are fine with no entry.
new_root
src <<'RS'
const COLS: &str = "id, name";
fn a(n: usize) -> String { format!("SELECT {COLS} FROM t WHERE id IN ({})", placeholders(n)) }
fn b(m: &str) -> String { format!("SELECT {c} FROM t WHERE a = ?1", c = store::COLUMNS) }
RS
ok run; says "2 formatted SQL sites"

# 2. A local variable in SQL text fails, and the message says what to do.
new_root
src <<'RS'
fn find(name: &str) -> String { let w = name; format!("SELECT id FROM t WHERE name = '{w}'") }
RS
no run; says "SQL text built with w"; says "bind values as parameters"

# 3. An inline value, a positional value and a method call all fail.
new_root
src <<'RS'
fn a(x: &str) -> String { format!("DELETE FROM t WHERE id = {x}") }
fn b(x: &str) -> String { format!("UPDATE t SET a = {} WHERE id = 1", x.trim()) }
fn c(x: &str) -> String { format!("INSERT INTO t (a) VALUES ('{}')", x) }
RS
no run; says "SQL text built with x"; says "SQL text built with x.trim()"

# 4. A reviewed entry lets the exact call through; changing the call asks for a new review.
new_root
src <<'RS'
fn find(limit: usize) -> String { format!("SELECT id FROM t LIMIT {limit}") }
RS
id=$(site_id)
allow <<TOML
[[allow]]
file = "crates/demo/src/db.rs"
id = "$id"
kind = "integer"
reason = "a usize row limit, never caller text"
TOML
ok run; says "1 reviewed by hand"
src <<'RS'
fn find(limit: usize) -> String { format!("SELECT id FROM t LIMIT {limit} OFFSET 0") }
RS
no run; says "no such call"

# 5. An entry needs a known kind and a reason, and may not be listed twice.
new_root
src <<'RS'
fn find(limit: usize) -> String { format!("SELECT id FROM t LIMIT {limit}") }
RS
id=$(site_id)
allow <<TOML
[[allow]]
file = "crates/demo/src/db.rs"
id = "$id"
kind = "trust-me"
reason = "x"
TOML
no run; says "kind must be one of"; says "a reason a person wrote is required"

# 6. An entry for a call that is constants only now, or gone, fails: the list does not rot.
new_root
src <<'RS'
const COLS: &str = "id";
fn a() -> String { format!("SELECT {COLS} FROM t") }
RS
id=$(site_id)
allow <<TOML
[[allow]]
file = "crates/demo/src/db.rs"
id = "$id"
kind = "fragment"
reason = "left over from before it was a constant"
TOML
no run; says "all constants now"

# 7. Test code, other macros and prose that is not SQL are left alone.
new_root
src <<'RS'
fn greeting(name: &str) -> String { format!("hello {name}, welcome") }
fn log(n: &str) -> String { format!("rows from {n}") }
#[cfg(test)]
mod tests {
    fn t(x: &str) -> String { format!("SELECT id FROM t WHERE a = '{x}'") }
}
RS
ok run; says "0 formatted SQL sites"

# 8. Parentheses and braces inside the SQL string, raw strings and comments do not confuse the cut.
new_root
src <<'RS'
const COLS: &str = "id";
fn a() -> String {
    // format!("SELECT {nope} FROM t") is only a comment
    let _s = "format!(\"SELECT {nope} FROM t\")";
    format!(r#"SELECT {COLS} FROM t WHERE (a = ?1 OR b IN ('(', ')')) AND c = "}}" "#)
}
RS
ok run; says "1 formatted SQL sites"

# 9. Appending a non-literal to a string named like SQL text fails; a literal or a constant is fine.
new_root
src <<'RS'
const JOIN: &str = " JOIN x";
fn a(sql: &mut String, tail: &str) { sql.push_str(" WHERE a = ?1"); sql.push_str(JOIN); sql.push_str(tail); }
RS
no run; says "SQL text built with tail"
new_root
src <<'RS'
const JOIN: &str = " JOIN x";
fn a(sql: &mut String) { sql.push_str(" WHERE a = ?1"); sql.push_str(JOIN); }
RS
ok run

# 10. write! into a buffer counts too.
new_root
src <<'RS'
fn a(out: &mut String, v: &str) { use std::fmt::Write; write!(out, "DELETE FROM t WHERE a = '{}'", v).unwrap(); }
RS
no run; says "SQL text built with v"

# 11. This repository passes its own audit.
root="$repo"
ok run; says "formatted SQL sites"

if [ "$fails" -ne 0 ]; then echo "$fails check(s) failed" >&2; exit 1; fi
echo "sql-format-audit tests passed"
