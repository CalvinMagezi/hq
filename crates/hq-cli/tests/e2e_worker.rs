//! The engine worker, run the way a host runs it: `hq e2e-worker` over a pipe.
//!
//! `tests/e2e_protocol/*.jsonl` are the engine's own recorded transcripts (copied from the pinned tag
//! by `scripts/sync-ekyuma-transcripts.sh`, which CI also uses to check they are current). Replaying
//! them here is what pins the protocol between the two programs: a new engine version that changes
//! a reply fails this test in the pull request that raises the tag.
//!
//! A transcript is lines: `# comment`, `> request`, `< expected reply`. Before use `{{BASE}}` becomes
//! the fixture app's address and `{{ref:text}}` the reference on the line of the last snapshot that
//! contains `text`. In an expected reply the string `"<any>"` matches any value; references and the
//! address are compared in normalised form.
#![cfg(all(unix, not(target_os = "android")))]

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::Value;

pub struct Worker {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Worker {
    pub fn start() -> Worker {
        let mut child = Command::new(env!("CARGO_BIN_EXE_hq"))
            .arg("e2e-worker")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("start the worker");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Worker {
            child,
            stdin,
            stdout,
        }
    }

    pub fn read_line(&mut self) -> String {
        let mut l = String::new();
        self.stdout.read_line(&mut l).expect("read a line");
        l.trim_end().to_owned()
    }

    pub fn send(&mut self, line: &str) -> String {
        writeln!(self.stdin, "{line}").unwrap();
        self.stdin.flush().unwrap();
        self.read_line()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn transcripts() -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/e2e_protocol");
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "jsonl"))
        .collect();
    v.sort();
    v
}

/// `e12-a1b2c3` and `e12-a1b2c3x1` become `eN-REF`.
fn normalise(s: &str, base: &str) -> String {
    let s = s.replace(base, "{{BASE}}");
    let b = s.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    while i < b.len() {
        let boundary = i == 0 || !b[i - 1].is_ascii_alphanumeric();
        if boundary && b[i] == b'e' {
            let mut j = i + 1;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            if j > i + 1 && j < b.len() && b[j] == b'-' {
                let k = j + 1;
                let mut m = k;
                while m < b.len() && b[m].is_ascii_hexdigit() && m - k < 6 {
                    m += 1;
                }
                if m - k == 6 {
                    if b.get(m) == Some(&b'x') {
                        m += 1;
                        while m < b.len() && b[m].is_ascii_digit() {
                            m += 1;
                        }
                    }
                    out.push_str("eN-REF");
                    i = m;
                    continue;
                }
            }
        }
        out.push(b[i] as char);
        i += 1;
    }
    out
}

fn norm_value(v: &Value, base: &str) -> Value {
    match v {
        Value::String(s) => Value::String(normalise(s, base)),
        Value::Array(a) => Value::Array(a.iter().map(|x| norm_value(x, base)).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| (k.clone(), norm_value(x, base)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn matches(expected: &Value, actual: &Value) -> bool {
    match (expected, actual) {
        (Value::String(e), _) if e == "<any>" => true,
        (Value::Object(e), Value::Object(a)) => {
            e.len() == a.len()
                && e.iter()
                    .all(|(k, ev)| a.get(k).is_some_and(|av| matches(ev, av)))
        }
        (Value::Array(e), Value::Array(a)) => {
            e.len() == a.len() && e.iter().zip(a).all(|(x, y)| matches(x, y))
        }
        _ => expected == actual,
    }
}

fn find_ref(snapshot: &str, needle: &str) -> String {
    let line = snapshot
        .lines()
        .find(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no line with {needle} in:\n{snapshot}"));
    let start = line
        .rfind(" [e")
        .unwrap_or_else(|| panic!("no reference on {line}"))
        + 2;
    line[start..line.len() - 1].to_owned()
}

fn resolve_refs(line: &str, last_snapshot: &str) -> String {
    let mut out = line.to_owned();
    while let Some(i) = out.find("{{ref:") {
        let end = out[i..].find("}}").expect("unclosed {{ref:") + i;
        let needle = out[i + 6..end].replace("\\\"", "\"");
        let r = find_ref(last_snapshot, &needle);
        out.replace_range(i..end + 2, &r);
    }
    out
}

struct Step {
    request: String,
    expected: Option<Value>,
}

fn parse(text: &str, base: &str, name: &str) -> (Vec<String>, Option<Value>, Vec<Step>) {
    let mut comments = Vec::new();
    let mut hello = None;
    let mut steps: Vec<Step> = Vec::new();
    for line in text.lines() {
        if let Some(c) = line.strip_prefix("# ") {
            comments.push(c.to_owned());
        } else if line.trim().is_empty() {
        } else if let Some(e) = line.strip_prefix("< ") {
            let v: Value = serde_json::from_str(&e.replace("{{BASE}}", base))
                .unwrap_or_else(|_| panic!("{name}: bad expected line {e}"));
            match steps.last_mut() {
                None => hello = Some(v),
                Some(last) => last.expected = Some(v),
            }
        } else if let Some(r) = line.strip_prefix("> ") {
            steps.push(Step {
                request: r.to_owned(),
                expected: None,
            });
        } else {
            panic!("{name}: a line must start with `> `, `< ` or `# `: {line}");
        }
    }
    (comments, hello, steps)
}

fn run(path: &Path) {
    let port = ekyuma_fixtures::start();
    let base = format!("http://127.0.0.1:{port}");
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    let (_comments, hello_expected, steps) =
        parse(&fs::read_to_string(path).unwrap(), &base, &name);
    let mut worker = Worker::start();
    let hello: Value = serde_json::from_str(&worker.read_line()).unwrap();
    assert_eq!(hello["hello"], "ekyuma", "{name}");
    assert_eq!(
        hello["protocol"], 1,
        "{name}: the engine speaks a protocol HQ does not know"
    );
    if let Some(e) = &hello_expected {
        assert!(
            matches(e, &hello),
            "{name}: hello {hello} does not match {e}"
        );
    }
    let mut last_snapshot = String::new();
    for (i, step) in steps.iter().enumerate() {
        let req = resolve_refs(&step.request.replace("{{BASE}}", &base), &last_snapshot);
        let line = worker.send(&req);
        let actual: Value = serde_json::from_str(&line)
            .unwrap_or_else(|_| panic!("{name} step {}: not JSON on stdout: {line}", i + 1));
        if let Some(t) = actual.pointer("/result/text").and_then(Value::as_str) {
            last_snapshot = t.to_owned();
        }
        let expected = step
            .expected
            .as_ref()
            .unwrap_or_else(|| panic!("{name} step {}: no expected reply", i + 1));
        let (want, got) = (norm_value(expected, &base), norm_value(&actual, &base));
        assert!(
            matches(&want, &got),
            "{name} step {}\nrequest:  {req}\nexpected: {want}\nactual:   {got}",
            i + 1
        );
    }
}

#[test]
fn every_engine_transcript_replays_through_hq() {
    let all = transcripts();
    assert!(!all.is_empty(), "no transcripts found");
    for p in all {
        run(&p);
    }
}

#[test]
fn the_worker_ignores_hq_env_files_and_prints_only_protocol_lines() {
    // A `.env` in the working directory must not reach the worker, and nothing but JSON may be on
    // stdout before the first request.
    let dir = std::env::temp_dir().join(format!("hq-e2e-env-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(".env"), "HQ_NOT_FOR_THE_WORKER=1\n").unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_hq"))
        .arg("e2e-worker")
        .current_dir(&dir)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("start the worker");
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut first = String::new();
    out.read_line(&mut first).unwrap();
    let hello: Value = serde_json::from_str(first.trim_end()).expect("first line is JSON");
    assert_eq!(hello["hello"], "ekyuma");
    drop(child.stdin.take());
    assert!(
        child.wait().unwrap().success(),
        "stdin closing is a clean end"
    );
    let mut rest = String::new();
    std::io::Read::read_to_string(&mut out, &mut rest).unwrap();
    assert_eq!(rest, "", "nothing after the hello line");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn bad_arguments_exit_2() {
    let status = Command::new(env!("CARGO_BIN_EXE_hq"))
        .args(["e2e-worker", "--nonsense"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(2));
}
