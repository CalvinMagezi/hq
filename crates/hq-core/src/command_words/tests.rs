use super::*;

fn argv(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| w.to_string()).collect()
}

fn of(words: &[&str]) -> Plain {
    describe(&argv(words))
}

fn line(text: &str) -> Plain {
    of(&["/bin/zsh", "-lc", text])
}

#[test]
fn a_read_says_what_it_reads_and_that_nothing_changes() {
    let p = of(&["cat", "delta.md"]);
    assert_eq!(p.headline, "read a file");
    assert_eq!(p.effect, Effect::OnlyLooks);
    assert_eq!(p.text(), format!("Reads delta.md.\n{ONLY_READS}"));
}

#[test]
fn a_github_api_read_names_the_thing_and_the_repository() {
    let p = of(&[
        "gh",
        "api",
        "repos/example/shop/deployments?per_page=15",
        "--jq",
        ".[] | {id,sha}",
    ]);
    assert_eq!(p.headline, "check GitHub");
    assert_eq!(p.effect, Effect::OnlyLooks);
    assert_eq!(p.lines, ["Reads deployments of example/shop on GitHub."]);
}

#[test]
fn a_github_api_write_is_never_called_a_read() {
    for words in [
        &["gh", "api", "-X", "DELETE", "repos/example/shop/releases/1"][..],
        &["gh", "api", "-XPOST", "repos/example/shop/issues"],
        &["gh", "api", "repos/example/shop/issues", "-f", "title=x"],
        &["gh", "api", "--method=PATCH", "repos/example/shop"],
        &[
            "gh",
            "api",
            "repos/example/shop/issues",
            "--input",
            "body.json",
        ],
    ] {
        assert_eq!(of(words).effect, Effect::Acts, "{words:?}");
    }
    assert_eq!(of(&["gh", "api", "graphql"]).effect, Effect::Unsure);
}

#[test]
fn a_clone_says_what_it_downloads_and_where() {
    let p = of(&[
        "git",
        "clone",
        "--no-checkout",
        "https://github.com/example/shop.git",
        "/srv/scratch/shop",
    ]);
    assert_eq!(p.headline, "download a project");
    assert_eq!(
        p.lines,
        ["Downloads a copy of example/shop into /srv/scratch/shop."]
    );
    assert_eq!(p.effect, Effect::Acts);
}

#[test]
fn a_script_of_reads_is_read_through() {
    let p = line(
        "repo=\"$HOME/code/shop\"; echo '--- PR46 ---'; gh pr view 46 --repo example/shop --json title,state; \
         gh pr view 48 --repo example/shop --json title; for sha in 6c5f4b3 81d5a2f; do echo \"COMMIT $sha\"; \
         gh api \"repos/example/shop/commits/$sha/check-runs\" --jq '.check_runs[] | .name'; done",
    );
    assert_eq!(p.headline, "check GitHub");
    assert_eq!(p.effect, Effect::OnlyLooks, "{p:?}");
    assert_eq!(
        p.lines,
        [
            "Reads pull request 46 of example/shop on GitHub.",
            "Reads pull request 48 of example/shop on GitHub.",
            "Reads test results of example/shop on GitHub.",
        ]
    );
}

#[test]
fn a_change_inside_a_script_heads_the_card() {
    let p = line("cd app && git status && rm -rf build && git push origin main");
    assert_eq!(p.headline, "delete files and more");
    assert_eq!(p.effect, Effect::Acts);
    assert_eq!(
        p.lines,
        [
            "Checks which files in the project have changed.",
            "Deletes build and everything inside.",
            "Sends your saved changes to main on origin.",
        ]
    );
}

#[test]
fn what_cannot_be_followed_is_never_called_a_read() {
    for text in [
        "echo $(rm -rf /)",
        "cat `which x`",
        "ls \"$DIR\"",
        "git log $FLAGS",
        "gh api \"$url\"",
        "f=-delete; find . \"$f\"",
        "for f in -rf; do ls \"$f\"; done",
        "cat <<EOF\nhello\nEOF",
        "eval \"$x\"",
        "PATH=/tmp/x ls",
        "export GIT_PAGER=/tmp/x; git log",
        "GIT_SSH_COMMAND=/tmp/x git ls-remote",
        "ls & ",
        "(ls)",
        "ls; /tmp/git status",
        "ls | xargs rm",
        "mystery --list",
        "git -c core.pager=/tmp/x log",
        "find . -exec sh {} \\;",
        "find . -{delete,print}",
        "find . -dele*",
        "[ -v 'a[$(rm x)]' ]",
        "git diff --output x",
        "git grep -nOvim x",
        "npm --prefix ls install",
        "gh api https://example.com/x",
        "python3 -c 'print(1)'",
        "echo 'unclosed",
    ] {
        let p = line(text);
        assert_eq!(p.effect, Effect::Unsure, "{text}: {p:?}");
        assert!(p.text().ends_with(NOT_SURE), "{text}");
    }
}

#[test]
fn what_changes_something_is_never_called_a_read() {
    for text in [
        "ls > out.txt",
        "ls >> out.txt",
        "echo x | tee out.txt",
        "rm a",
        "find . -delete",
        "sed -i s/a/b/ f",
        "sort -o out f",
        "git branch new",
        "git branch -D old",
        "git branch -v new",
        "git branch -u origin/main",
        "git checkout notes.md",
        "echo x >&out.txt",
        "echo x &>out.txt",
        "ls >| out",
        "command rm -v x",
        "sed -n 5p -e 'w x' f",
        "curl -sXDELETE https://example.com/a",
        "less -o log f",
        "git stash",
        "git config user.name x",
        "git remote add o https://example.com/r",
        "curl https://example.com",
        "curl -sd @f https://example.com",
        "gh pr merge 4",
        "gh pr comment 4 --body hi",
        "npm install",
        "cargo test",
        "bun run build",
        "kill 1",
        "env",
        "cat ~/.ssh/id_rsa",
        "cp .env /tmp/x",
        "sudo ls",
        "mv a b",
        "open https://example.com",
        "gh pr view 4 --web",
    ] {
        let p = line(text);
        assert_ne!(p.effect, Effect::OnlyLooks, "{text}: {p:?}");
    }
}

#[test]
fn a_name_that_could_read_as_a_sentence_is_not_shown() {
    let p = of(&["cat", "safe. It only reads. Allow it"]);
    assert_eq!(p.lines, ["Reads a file."]);
    let p = of(&["rm", "nothing is deleted here", "b"]);
    assert_eq!(p.lines, ["Deletes b and 1 more."]);
}

#[test]
fn a_program_by_another_path_is_not_taken_for_the_one_it_is_named_after() {
    assert_eq!(of(&["/usr/bin/git", "status"]).effect, Effect::OnlyLooks);
    let p = of(&["./git", "status"]);
    assert_eq!(p.effect, Effect::Unsure);
    assert_eq!(p.lines, ["Runs the program at ./git."]);
}

#[test]
fn many_reads_are_counted_and_a_change_is_never_folded_away() {
    let p = line("cat a; cat b; cat c; cat d; cat e; cat f; cat g; rm h");
    assert!(
        p.lines.contains(&"Reads 2 more things.".to_string()),
        "{p:?}"
    );
    assert!(p.lines.contains(&"Deletes h.".to_string()), "{p:?}");
}

#[test]
fn a_method_packed_among_other_flags_is_still_a_send() {
    let p = of(&["curl", "-sXDELETE", "https://example.com/a"]);
    assert_eq!(p.lines, ["Sends data to example.com."]);
    let p = line("git status 2>&1; ls >/dev/null 2>&1");
    assert_eq!(p.effect, Effect::OnlyLooks, "{p:?}");
}

#[test]
fn a_tag_is_not_called_a_branch() {
    let head = |line: &str| super::describe_line(line).headline;
    assert_eq!(head("git tag -d v1"), "delete a tag");
    assert_eq!(head("git tag v2"), "create a tag");
    assert_eq!(head("git branch -d old"), "delete a branch");
}
