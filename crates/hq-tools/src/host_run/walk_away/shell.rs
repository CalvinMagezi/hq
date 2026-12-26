//! A shell line (`sh -c "cd app && pnpm test 2>&1 | tail -40"`) read as the plain commands it is
//! made of, so each can be judged the way it would be on its own.
//!
//! Only what can be read with certainty is read: words, quotes with nothing to expand in them,
//! `&&`, `||`, `;`, `|`, a new line, and output sent to `/dev/null`, folded into it or sent to a
//! plainly named file. A variable, a
//! substitution, a glob, a subshell, a redirect to a full path, a background `&` or an escape gives
//! `None`, and the line is not judged at all (it goes to the owner as a script line always did).

/// How a step follows the one before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::host_run) enum Joined {
    First,
    /// `&&`: only when the step before worked.
    And,
    /// `||`: only when it did not.
    Or,
    /// `;` or a new line: whatever happened.
    Then,
    /// `|`: reads what the step before prints.
    Pipe,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::host_run) struct Step {
    pub argv: Vec<String>,
    pub joined: Joined,
    /// The files its output is sent to (`> build.log`), as they were written.
    pub writes: Vec<String>,
}

const MAX_STEPS: usize = 12;

/// Settings a step may start with (`CI=1 pnpm test`): they change how a build talks or counts,
/// never which program runs or where it looks for one.
const PLAIN_SETTINGS: &[&str] = &[
    "CI",
    "NODE_ENV",
    "RUST_BACKTRACE",
    "RUST_LOG",
    "CARGO_INCREMENTAL",
    "CARGO_TERM_COLOR",
    "FORCE_COLOR",
    "NO_COLOR",
    "TZ",
    "LANG",
    "LC_ALL",
];

/// The line a shell was given, when `argv` is a shell given one and nothing else.
pub(in crate::host_run) fn line<'a>(argv: &[&'a str]) -> Option<&'a str> {
    let (program, rest) = argv.split_first()?;
    let program = program.strip_prefix("/bin/").unwrap_or(program);
    if !matches!(program, "sh" | "bash" | "zsh") {
        return None;
    }
    match rest {
        ["-c" | "-lc" | "-ec" | "-lec" | "-euc", line] | ["-l" | "-e", "-c", line] => Some(line),
        _ => None,
    }
}

/// The steps of `line`, or `None` when any of it cannot be read with certainty.
pub(in crate::host_run) fn steps(line: &str) -> Option<Vec<Step>> {
    steps_from(line, None)
}

/// [`steps`], with a `~` that stands for the home folder read as `home` where there is one.
pub(in crate::host_run) fn steps_from(line: &str, home: Option<&str>) -> Option<Vec<Step>> {
    let chars: Vec<char> = line.trim().chars().collect();
    let mut out: Vec<Step> = Vec::new();
    let mut argv: Vec<String> = Vec::new();
    let mut writes: Vec<String> = Vec::new();
    let mut joined = Joined::First;
    // The word being read; `Some("")` once a quote opened it, so `''` is a word.
    let mut word: Option<String> = None;
    // Whether any of it was in quotes: `'1'>x` is the word `1`, `1>x` is not.
    let mut quoted = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\'' => {
                let end = (i + 1..chars.len()).find(|j| chars[*j] == '\'')?;
                word.get_or_insert_default().extend(&chars[i + 1..end]);
                quoted = true;
                i = end;
            }
            '"' => {
                let end = (i + 1..chars.len()).find(|j| chars[*j] == '"')?;
                let inner = &chars[i + 1..end];
                if inner.iter().any(|c| matches!(c, '$' | '`' | '\\' | '!')) {
                    return None;
                }
                word.get_or_insert_default().extend(inner);
                quoted = true;
                i = end;
            }
            ' ' | '\t' => {
                argv.extend(word.take());
                quoted = false;
            }
            '>' => {
                i = output_sent(&chars, i, quoted, &mut word, &mut argv, &mut writes)?;
                quoted = false;
                continue;
            }
            '&' | '|' | ';' | '\n' => {
                argv.extend(word.take());
                quoted = false;
                let twice = chars.get(i + 1) == Some(&c);
                let next = match (c, twice) {
                    ('&', true) => Joined::And,
                    ('|', true) => Joined::Or,
                    ('|', false) if chars.get(i + 1) != Some(&'&') => Joined::Pipe,
                    (';', false) | ('\n', _) => Joined::Then,
                    _ => return None,
                };
                if argv.is_empty() {
                    // A blank line, or a line break after `&&`: nothing to end.
                    if c != '\n' {
                        return None;
                    }
                    i += 1;
                    continue;
                }
                out.push(Step {
                    argv: std::mem::take(&mut argv),
                    joined,
                    writes: std::mem::take(&mut writes),
                });
                joined = next;
                i += if matches!(next, Joined::And | Joined::Or) {
                    2
                } else {
                    1
                };
                continue;
            }
            '$' | '`' | '\\' | '(' | ')' | '{' | '}' | '<' | '*' | '?' | '[' | ']' | '!' | '^' => {
                return None;
            }
            // Only at the start of a word do these mean something else to a shell.
            '~' if word.is_none() => {
                // `~alice` is somebody else's.
                if chars.get(i + 1).is_some_and(|c| !"/ \t\n;|&".contains(*c)) {
                    return None;
                }
                word = Some(home?.to_string());
            }
            '#' | '=' if word.is_none() => return None,
            c if c.is_control() => return None,
            c => word.get_or_insert_default().push(c),
        }
        i += 1;
    }
    argv.extend(word.take());
    if argv.is_empty() {
        // A line may end in `;`, never in an operator that waits for more.
        if joined != Joined::Then {
            return None;
        }
    } else {
        out.push(Step {
            argv,
            joined,
            writes,
        });
    }
    (!out.is_empty() && out.len() <= MAX_STEPS).then_some(out)
}

/// `>/dev/null`, `2>/dev/null`, `2>&1` and `> build.log`, from the `>` at `at`. Gives
/// where reading goes on. Only what every shell reads alike: `&>` is not here, since dash takes it
/// for `&` and runs the words that follow, and no other number may stand before the `>`. A file it writes is added to `writes`; one named by a full path, a
/// variable or in quotes is not read.
fn output_sent(
    chars: &[char],
    at: usize,
    quoted: bool,
    word: &mut Option<String>,
    argv: &mut Vec<String>,
    writes: &mut Vec<String>,
) -> Option<usize> {
    let number = !quoted
        && word
            .as_deref()
            .is_some_and(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_digit()));
    if !number {
        argv.extend(word.take());
    } else if !matches!(word.take().as_deref(), Some("1" | "2")) {
        return None;
    }
    let rest: String = chars[at + 1..].iter().collect();
    let (skipped, tail) = match rest.strip_prefix('>') {
        Some(tail) => (1, tail.to_string()),
        None => (0, rest),
    };
    let blanks = tail.chars().take_while(|c| *c == ' ').count();
    let target = &tail[blanks..];
    let length = if target.starts_with("/dev/null") {
        "/dev/null".len()
    } else if blanks == 0 && (target.starts_with("&1") || target.starts_with("&2")) {
        2
    } else {
        let name: String = target
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || "._-/".contains(*c))
            .collect();
        if name.is_empty() || name.starts_with('/') {
            return None;
        }
        writes.push(name.clone());
        name.len()
    };
    // The target ends here: `/dev/nullx` is a file.
    target
        .chars()
        .nth(length)
        .is_none_or(|c| " \t\n;|&".contains(c))
        .then_some(at + 1 + skipped + blanks + length)
}

/// `argv` without the plain settings it starts with. `None` when nothing is left to run.
pub(in crate::host_run) fn without_settings(argv: &[String]) -> Option<&[String]> {
    let argv = match argv.first().map(String::as_str) {
        Some("env") => &argv[1..],
        _ => argv,
    };
    let settings = argv
        .iter()
        .take_while(|w| {
            w.split_once('=')
                .is_some_and(|(name, _)| PLAIN_SETTINGS.contains(&name))
        })
        .count();
    let left = &argv[settings..];
    (!left.is_empty()).then_some(left)
}

/// Whether `argv` only reshapes what is piped into it: it names no file, writes none and runs
/// nothing.
pub(in crate::host_run) fn reshapes(argv: &[&str]) -> bool {
    let Some((program, rest)) = argv.split_first() else {
        return false;
    };
    let number = |w: &str| !w.is_empty() && w.len() <= 6 && w.bytes().all(|b| b.is_ascii_digit());
    // Every word is a flag made of `letters` and digits, or a number.
    let flags = |letters: &str| {
        rest.iter().all(|w| {
            number(w)
                || w.strip_prefix(['-', '+']).is_some_and(|f| {
                    !f.is_empty() && f.chars().all(|c| c.is_ascii_digit() || letters.contains(c))
                })
        })
    };
    match *program {
        "head" | "tail" => flags("nc"),
        "wc" => flags("lwcm"),
        "sort" => flags("rnufhVbk,"),
        "uniq" => flags("cdui"),
        "cat" | "nl" => flags("nb"),
        "tr" => (1..=3).contains(&rest.len()),
        "cut" => {
            let mut value = false;
            rest.iter().all(|w| {
                let ok = value || (w.starts_with('-') && !w.starts_with("--"));
                value = !value && matches!(*w, "-d" | "-f" | "-c");
                ok
            })
        }
        "sed" => matches!(rest, ["-n", script] if !script.is_empty()
            && script.chars().all(|c| c.is_ascii_digit() || ",$p;".contains(c))),
        "grep" | "egrep" | "rg" => one_pattern(rest, number),
        _ => false,
    }
}

/// A search of what is piped in: known flags and exactly one pattern, so no word can be a file.
fn one_pattern(rest: &[&str], number: impl Fn(&str) -> bool) -> bool {
    let mut patterns = 0;
    let mut i = 0;
    while i < rest.len() {
        match rest[i] {
            "-A" | "-B" | "-C" | "-m" => {
                i += 1;
                if !rest.get(i).is_some_and(|n| number(n)) {
                    return false;
                }
            }
            "-e" => {
                i += 1;
                patterns += usize::from(rest.get(i).is_some());
            }
            w if w.starts_with('-') => {
                let bundle = &w[1..];
                if bundle.is_empty()
                    || !bundle
                        .chars()
                        .all(|c| c.is_ascii_digit() || "inEFvcowxqABCm".contains(c))
                {
                    return false;
                }
            }
            _ => patterns += 1,
        }
        i += 1;
    }
    patterns == 1 || (patterns > 1 && rest.iter().filter(|w| **w == "-e").count() == patterns)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argvs(line: &str) -> Option<Vec<(Joined, String)>> {
        Some(
            steps(line)?
                .into_iter()
                .map(|s| (s.joined, s.argv.join("·")))
                .collect(),
        )
    }

    #[test]
    fn a_line_is_read_as_its_steps() {
        assert_eq!(
            argvs("cd app && CI=1 pnpm test 2>&1 | tail -40; echo 'all done'"),
            Some(vec![
                (Joined::First, "cd·app".into()),
                (Joined::And, "CI=1·pnpm·test".into()),
                (Joined::Pipe, "tail·-40".into()),
                (Joined::Then, "echo·all done".into()),
            ])
        );
        assert_eq!(
            argvs("make a > /dev/null 2>/dev/null || make b\nmake c;"),
            Some(vec![
                (Joined::First, "make·a".into()),
                (Joined::Or, "make·b".into()),
                (Joined::Then, "make·c".into()),
            ])
        );
        // In quotes a number stays a word, as the shell keeps it.
        assert_eq!(
            argvs("make '1'>/dev/null"),
            Some(vec![(Joined::First, "make·1".into())])
        );
        assert_eq!(
            argvs("grep \"a b\" x.txt"),
            Some(vec![(Joined::First, "grep·a b·x.txt".into())])
        );
    }

    #[test]
    fn anything_a_shell_would_expand_write_or_leave_running_is_not_read() {
        for line in [
            "echo $HOME",
            "echo \"$HOME\"",
            "echo `id`",
            "echo $(id)",
            "(make a)",
            "make a > /tmp/out.txt",
            "make a > $OUT",
            "make a > \"a b\"",
            "make a > out*",
            "make a > ~/x",
            "make a > /dev/nullx",
            "make a >&3",
            "cat < x",
            "cat <<EOF",
            "make a & make b",
            "make a &",
            "make a |& tail",
            "rm *.txt",
            "ls ~/x",
            "ls a?",
            "echo a\\ b",
            "=make a",
            "make a &&",
            "&& make a",
            "make a ;; make b",
            "echo 'open",
            "",
            "{ make a; }",
            // `sh` may be dash: there `&>` leaves `make a` running and starts the next word.
            "make a &>/dev/null",
            "echo &>/dev/null make a",
            // A number before `>` other than 1 or 2 is a file descriptor, not a word.
            "make a 3>/dev/null",
            "make a 12>out.log",
        ] {
            assert_eq!(steps(line), None, "{line:?}");
        }
    }

    #[test]
    fn a_file_the_output_goes_to_is_named() {
        let read =
            steps("make a > out/build.log 2>&1; tail -3 out/build.log | sort >>b.txt").unwrap();
        let writes: Vec<_> = read.iter().map(|s| s.writes.join(",")).collect();
        assert_eq!(writes, ["out/build.log", "", "b.txt"]);
        assert_eq!(read[0].argv, ["make", "a"]);
        assert!(steps("make a > /dev/null").unwrap()[0].writes.is_empty());
    }

    #[test]
    fn only_a_shell_with_one_line_is_a_line() {
        assert_eq!(line(&["sh", "-c", "make"]), Some("make"));
        assert_eq!(line(&["/bin/bash", "-lc", "make"]), Some("make"));
        assert_eq!(line(&["bash", "-l", "-c", "make"]), Some("make"));
        assert_eq!(line(&["bash", "x.sh"]), None);
        assert_eq!(line(&["sh", "-c", "make", "x"]), None);
        assert_eq!(line(&["/tmp/sh", "-c", "make"]), None);
    }

    #[test]
    fn a_pipe_may_end_in_what_only_reshapes_it() {
        for ok in [
            &["tail", "-40"][..],
            &["head", "-n", "20"],
            &["tail", "-n", "+5"],
            &["wc", "-l"],
            &["sort", "-rn"],
            &["uniq", "-c"],
            &["grep", "-iE", "error|warn"],
            &["grep", "-A", "3", "FAILED"],
            &["cut", "-d", " ", "-f1"],
            &["tr", "a", "b"],
            &["sed", "-n", "1,40p"],
        ] {
            assert!(reshapes(ok), "{ok:?}");
        }
        for no in [
            &["tail", "-f", "x.log"][..],
            &["head", "secrets.txt"],
            &["sort", "-o", "x"],
            &["grep", "x", "file"],
            &["grep", "-f", "file"],
            &["grep", "-r", "x"],
            &["sed", "-i", "s/a/b/"],
            &["sed", "-n", "w x"],
            &["tee", "x"],
            &["xargs", "rm"],
            &["sh"],
            &["cut", "-f1", "file"],
        ] {
            assert!(!reshapes(no), "{no:?}");
        }
    }

    #[test]
    fn plain_settings_come_off_and_others_stay() {
        let s = |w: &[&str]| w.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        assert_eq!(
            without_settings(&s(&["CI=1", "NODE_ENV=test", "pnpm", "test"])),
            Some(&s(&["pnpm", "test"])[..])
        );
        // Not on the list: it stays, and no program is called that.
        assert_eq!(
            without_settings(&s(&["PATH=/tmp", "make"])),
            Some(&s(&["PATH=/tmp", "make"])[..])
        );
        assert_eq!(without_settings(&s(&["CI=1"])), None);
    }
}
