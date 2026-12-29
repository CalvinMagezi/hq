use serde_json::{Value, json};

use super::script_of_reads;

const APP: &str = "/Users/alice/Documents/GitHub/app";

fn zsh(line: &str) -> Value {
    json!({ "host": "laptop", "cwd": APP, "argv": ["/bin/zsh", "-lc", line] })
}

const LOOP: &str = "repo=\"$HOME/Documents/GitHub/app\"; echo '--- 46 ---'; \
    gh pr view 46 --repo acme/app --json title,state 2>&1; for sha in 1a2b3c4 5d6e7f8; do \
    echo \"COMMIT $sha\"; gh api \"repos/acme/app/commits/$sha/check-runs\" \
    --jq '.check_runs[] | select(.id > 1) | .name'; done";

#[test]
fn a_script_of_looks_goes_back_to_the_model() {
    let mut said_it_needs_more = zsh(LOOP);
    said_it_needs_more["full_access"] = json!(true);
    for args in [
        zsh(LOOP),
        said_it_needs_more,
        zsh("for n in 1 2; do gh issue view $n -R acme/app; done"),
        zsh("echo '--- runs'; gh run list | head -5; gh pr view 3 # the last ones"),
    ] {
        let told = script_of_reads(&args).unwrap_or_else(|| panic!("{args}"));
        assert!(told.contains("nobody was asked"), "{told}");
    }
}

#[test]
fn anything_that_does_more_than_look_is_the_owners() {
    for line in [
        "for n in 1 2; do gh pr close $n; done",
        "for n in 1 2; do gh api repos/acme/app/pulls/$n -X DELETE; done",
        "for n in 1 2; do gh api repos/acme/app/issues -f title=$n; done",
        "for n in 1 2; do gh pr view $n > out.txt; done",
        "for n in $(cat list); do gh pr view $n; done",
        "for n in 1 2; do gh pr view $n; rm -r build; done",
        "for n in 1 2; do gh pr view $n; curl example.com; done",
        "gh pr view 1 && gh pr view 2 && python3 -c 'print(1)'",
        // One read and a pipe: the model may say it needs the line as it is.
        "if true; then gh run list | head -5; fi",
        // Nothing here reads GitHub: a local script is judged by the wall as before.
        "for f in a b; do cat $f; done",
    ] {
        assert_eq!(script_of_reads(&zsh(line)), None, "{line}");
    }
}

#[test]
fn a_call_that_is_no_script_is_left_alone() {
    let args = json!({ "cwd": APP, "argv": ["gh", "pr", "view", "1"] });
    assert_eq!(script_of_reads(&args), None);
}
