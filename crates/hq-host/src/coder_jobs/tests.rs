use super::*;
use std::process::Command;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

struct Place {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    run_dir: PathBuf,
    repo: PathBuf,
    commit: String,
    hq: crate::sandbox::HqPaths,
}

impl Place {
    fn new() -> Self {
        // Not under /tmp, which the wall replaces.
        let tmp = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let (root, run_dir, repo) = (base.join("root"), base.join("run"), base.join("repo"));
        for dir in [&root, &run_dir, &repo] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(run_dir.join("operator.token"), "TOP-SECRET-VALUE").unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "start"]);
        let commit = git(&repo, &["rev-parse", "HEAD"]);
        Self {
            _tmp: tmp,
            root,
            run_dir,
            repo,
            commit,
            hq: crate::sandbox::HqPaths::default(),
        }
    }

    fn ground(&self) -> Ground<'_> {
        Ground {
            root: &self.root,
            run_dir: &self.run_dir,
            hq: &self.hq,
        }
    }

    /// Starts `script` under `sh` in place of the worker.
    fn open(&self, jobs: &Jobs, job: &str, script: &str) -> Result<Value, Failure> {
        let params = OpenParams {
            job: job.into(),
            repo: self.repo.display().to_string(),
            commit: self.commit.clone(),
        };
        jobs.open(
            &self.ground(),
            &params,
            Path::new("/bin/sh"),
            &["-c", script],
        )
    }

    fn call(&self, jobs: &Jobs, method: &str, params: Value) -> Result<Value, Failure> {
        jobs.call(&self.ground(), method, &params)
    }

    /// The next whole line the job says, or the state it is in instead.
    fn line(&self, jobs: &Jobs, job: &str) -> Result<String, String> {
        let mut line = String::new();
        let mut offset = 0;
        for _ in 0..100 {
            let got = self
                .call(
                    jobs,
                    "coder.recv",
                    json!({ "job": job, "offset": offset, "wait_ms": 500 }),
                )
                .unwrap();
            match got["state"].as_str().unwrap() {
                "line" => {
                    line.push_str(got["piece"].as_str().unwrap());
                    offset = got["next"].as_u64().unwrap() as usize;
                    if !got["more"].as_bool().unwrap() {
                        return Ok(line);
                    }
                }
                "idle" => continue,
                other => return Err(other.to_string()),
            }
        }
        Err("idle".into())
    }
}

/// Reads one line, says what it got, edits the tree, then tries to reach what it must not.
const ECHO: &str = r#"
read -r line
printf 'got %s\n' "$line"
echo two >> a.txt
printf 'token %s\n' "$(cat "$0" 2>/dev/null)"
"#;

#[test]
fn a_job_carries_lines_both_ways_behind_the_wall_and_leaves_nothing_behind() {
    if hq_sandbox::backend().is_none() {
        return;
    }
    let place = Place::new();
    let jobs = Jobs::default();
    let secret = place.run_dir.join("operator.token");
    let script = ECHO.replace("$0", &secret.display().to_string());
    let tree = PathBuf::from(
        place.open(&jobs, "one", &script).unwrap()["path"]
            .as_str()
            .unwrap(),
    );
    assert_eq!(
        std::fs::read_to_string(tree.join("a.txt")).unwrap(),
        "one\n"
    );

    // A line sent in two pieces arrives as one.
    let long = "x".repeat(PIECE + 10);
    for (piece, last) in [("start ", false), (long.as_str(), true)] {
        place
            .call(
                &jobs,
                "coder.send",
                json!({ "job": "one", "piece": piece, "last": last }),
            )
            .unwrap();
    }
    assert_eq!(place.line(&jobs, "one"), Ok(format!("got start {long}")));
    assert_eq!(place.line(&jobs, "one"), Ok("token".to_string()));
    assert_eq!(place.line(&jobs, "one"), Err("gone".to_string()));
    assert_eq!(
        std::fs::read_to_string(tree.join("a.txt")).unwrap(),
        "one\ntwo\n"
    );
    assert_eq!(
        std::fs::read_to_string(place.repo.join("a.txt")).unwrap(),
        "one\n",
        "the checkout itself is not touched"
    );

    place
        .call(&jobs, "coder.close", json!({ "job": "one" }))
        .unwrap();
    assert!(!tree.exists());
    assert_eq!(
        place
            .call(&jobs, "coder.recv", json!({ "job": "one" }))
            .unwrap_err()
            .0,
        "no_job"
    );
}

#[test]
fn two_jobs_at_most_and_stopping_all_ends_them() {
    if hq_sandbox::backend().is_none() {
        return;
    }
    let place = Place::new();
    let jobs = Jobs::default();
    let tree = |v: Value| PathBuf::from(v["path"].as_str().unwrap());
    let a = tree(place.open(&jobs, "a", "sleep 60").unwrap());
    let b = tree(place.open(&jobs, "b", "sleep 60").unwrap());
    assert_eq!(place.open(&jobs, "c", "sleep 60").unwrap_err().0, "busy");
    let began = Instant::now();
    jobs.stop_all();
    assert!(began.elapsed() < Duration::from_secs(20));
    assert!(!a.exists() && !b.exists());
}

#[test]
fn a_job_is_refused_before_anything_starts() {
    let place = Place::new();
    let jobs = Jobs::default();
    let repo = place.repo.display().to_string();
    let refuse = |job: &str, repo: &str, commit: &str| {
        place
            .call(
                &jobs,
                "coder.open",
                json!({ "job": job, "repo": repo, "commit": commit }),
            )
            .unwrap_err()
            .0
    };
    assert_eq!(refuse("../x", &repo, &place.commit), "invalid_params");
    assert_eq!(refuse("x", &repo, "--upload-pack=true"), "invalid_params");
    if hq_sandbox::backend().is_none() {
        assert_eq!(refuse("x", &repo, &place.commit), "no_sandbox");
        return;
    }
    assert_eq!(refuse("x", "/no/such/folder", &place.commit), "not_a_repo");
    assert_eq!(refuse("x", &repo, &"0".repeat(40)), "missing_commit");
}
