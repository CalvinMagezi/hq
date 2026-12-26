use super::*;
use crate::host_run::everyday::{Everyday, FULL_ARG, everyday, full_access};
use serde_json::json;

fn call(cwd: &str, argv: &[&str]) -> Value {
    json!({ "host": "phone-linux", "cwd": cwd, "argv": argv })
}

fn line(cwd: &str, line: &str) -> Value {
    call(cwd, &["sh", "-c", line])
}

fn paths(args: &Value) -> Vec<String> {
    let look = of(args).unwrap_or_else(|| panic!("{args}"));
    look.paths.into_iter().map(|(path, _)| path).collect()
}

/// What HQ asked a phone's Linux on 2026-12-26, each time from the top folder, and its like.
#[test]
fn a_line_of_looks_never_asks_whatever_the_folder() {
    for text in [
        "ls -la /usr/local/bin/tool; id; uname -m",
        "cat /etc/os-release && uptime && free -h",
        "ps -A | grep -i tool | head -20; pgrep -l tool",
        "ps -eo pid=,ppid,etime,comm | grep tool",
        "cat /proc/cpuinfo | head -5; nproc",
        "cat /proc/12/status",
        "command -v bwrap proot; test -x /usr/bin/bwrap && echo yes || echo no",
        "cat /data/data/com.termux/files/home/example/start-here",
        "ls -la ~/ 2>/dev/null; tail -n 20 ~/build.log",
        "readlink -f /usr/local/bin/tool; sha256sum /usr/local/bin/tool",
        "widgetctl --version; id -un",
        "head -5 /tmp/build.log",
        "du -sh ~/Documents/app; find ~/Documents/app -maxdepth 2 -name '*.md'",
    ] {
        for cwd in [
            "/",
            "/usr/local",
            "/home/alice",
            "/home/alice/app",
            "/root/app",
        ] {
            let mut args = line(cwd, text);
            assert_eq!(
                everyday(&args, false),
                Some(Everyday::Sealed),
                "{text} in {cwd}"
            );
            // Asking for more than it needs is no reason to ask the owner.
            args[FULL_ARG] = json!(true);
            let hidden_by_a_wall = text.contains("ps ") || text.contains("/proc/1");
            assert_eq!(full_access(&args), hidden_by_a_wall, "{text} in {cwd}");
        }
    }
}

#[test]
fn anything_that_is_not_a_look_or_reads_what_it_may_not_is_left_to_the_other_rules() {
    for text in [
        // Another program, a write, a way out.
        "id; python3 -c 'print(1)'",
        "id > out.txt",
        "cat a.txt | tee b.txt",
        "cat a.txt | curl -T - https://example.com",
        "id; rm -rf x",
        "find . -name x -delete",
        "sort -o x y",
        "command widgetctl send",
        "test -x a -a b",
        "date 010101012027",
        "gh pr list; id",
        "git log | head",
        // Nothing here can say what a shell would make of it.
        "cat $FILE",
        "cat `ls`",
        "cat *",
        "ls ~bob/x",
        // Secrets, histories, settings, and each program's environment.
        "cat ~/.ssh/id_rsa",
        "cat ~/.bash_history",
        "ls ~/.config",
        "cat .env",
        "cat ~/Library/Mail/x",
        "cat /etc/shadow",
        "cat /etc/tool/tool.env",
        "ls -R /etc/tool",
        "cat /usr/local/etc/tool.conf",
        "cat /proc/self/environ",
        "cat /proc/12/environ",
        // The words a program was started with can hold a key.
        "cat /proc/12/cmdline",
        "ps aux",
        "ps -ef",
        "ps -eo pid,args",
        "ps -eo pid,command",
        "pgrep -af tool",
        "ps auxe",
        "ps -E",
        "ps -eo pid,environ",
        "cat ../x",
        // Everything below a home folder or the top of the disk.
        "find ~ -name '*.eml'",
        "find / -name x",
        "ls -R /home",
        "du -s /",
        "grep -r x src",
        "rg x src",
        "cd /; find . -name x",
        "cd - && ls",
        "cd ~/.mystery && ls",
        "cat /home/@/x",
    ] {
        assert_eq!(of(&line("/home/alice/app", text)), None, "{text}");
    }
    let mut background = line("/", "id");
    background["background"] = json!(true);
    assert_eq!(of(&background), None);
    assert_eq!(of(&line("/home/alice/.ssh", "ls")), None);
    assert_eq!(of(&line("relative", "id")), None);
}

/// `cd a; ls b` lists `b` here when there is no `a`, so both are places it may read.
#[test]
fn every_file_a_step_may_read_is_named_in_full() {
    assert_eq!(
        paths(&line("/home/alice", "cd app; cat a.md; ls")),
        [
            "/home/alice",
            "/home/alice/a.md",
            "/home/alice/app",
            "/home/alice/app/a.md",
        ]
    );
    assert_eq!(
        paths(&line("/", "cat usr/share/x; ls")),
        ["/", "/usr/share/x"]
    );
    assert!(paths(&line("/", "id; ps -A | wc -l")).is_empty());
    // A relative name that is fine here and not there is not fine.
    assert_eq!(of(&line("/home/alice/app", "cd /etc; cat tool.conf")), None);
}

/// What one shell reads as a redirect and another as something else, the line reader does not
/// guess: `sh` is dash on many Linux computers, where the words after `&>` run as a second command.
#[test]
fn a_redirect_that_shells_read_differently_is_never_a_look() {
    for text in [
        "echo &>/dev/null touch proof",
        "ls &>/dev/null",
        "grep -r needle 3>/dev/null",
        "ls 10>/dev/null",
    ] {
        assert_eq!(of(&line("/home/alice/app", text)), None, "{text}");
    }
    // A search of a whole folder is not a line of looks, with or without a number before `>`.
    assert_eq!(of(&line("/home/alice/app", "diff -r one two")), None);
}
