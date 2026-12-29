//! A script whose steps only look, which HQ cannot read with certainty (a loop, a variable).
//!
//! As it stands it would go to the owner, and a script that reads GitHub cannot run sealed. Each
//! of its commands on its own needs no card, so the model is told to send them that way. Saying so
//! runs nothing, so a script judged wrongly here costs one more call and nothing else.

use serde_json::Value;

use super::super::{jobs, words};
use super::{LOOKERS, Need, everyday, name_of, need, shell_line};

/// What the model is told instead of the owner being asked, or `None`.
pub(super) fn script_of_reads(args: &Value) -> Option<String> {
    if jobs::background(args) {
        return None;
    }
    let argv = words(args)?;
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    let line = shell_line(&argv)?;
    let cwd = args.get("cwd").and_then(Value::as_str)?;
    // One that runs with no card as it is stays as it is.
    if everyday(args, super::super::runs_unasked_here(cwd)).is_some() {
        return None;
    }
    let commands = commands(line)?;
    let (mut reads, mut loops) = (0, false);
    for command in &commands {
        reads += usize::from(only_looks(command)?);
        loops |= command.first().is_some_and(|w| w == "for");
    }
    // A single read with a pipe after it is `as_its_own_call`'s: there `full_access` is how the
    // model says it needs the line as it is. A loop or a run of reads can always be sent apart.
    (reads >= 2 || (reads == 1 && loops)).then(|| {
        "Not run, and nobody was asked. Every step of this script only looks, but HQ cannot tell \
         that from a script, so it would have to ask the owner about all of it. Send each command \
         as its own host_run call, with no shell around it and any loop or variable written out: \
         none of those needs a card. Use --jq or --json to pick what you need."
            .to_string()
    })
}

/// `Some` when the command only looks, telling whether it uses the GitHub login.
fn only_looks(command: &[String]) -> Option<bool> {
    let mut rest: Vec<&str> = command.iter().map(String::as_str).collect();
    while let Some(first) = rest.first() {
        let assigns = first.split_once('=').is_some_and(|(name, _)| {
            !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        });
        if matches!(
            *first,
            "then" | "do" | "else" | "elif" | "if" | "while" | "until" | "!" | "{" | "}" | "time"
        ) || assigns
        {
            rest.remove(0);
        } else {
            break;
        }
    }
    let Some(program) = rest.first().map(|p| name_of(p)) else {
        return Some(false);
    };
    match program {
        // The head of a loop, the end of a block, and words that only steer the shell.
        "for" | "done" | "fi" | "[" | "[[" | "set" | "sleep" | "continue" | "break" | "export" => {
            Some(false)
        }
        "gh" => gh_looks(&rest[1..]).then_some(true),
        "git" => (need(&rest) == Need::Nothing).then_some(false),
        name => (LOOKERS.contains(&name) && need(&rest) == Need::Nothing).then_some(false),
    }
}

/// A `gh` command that reads: a view or a list, or an `api` call with no body and no other method.
fn gh_looks(rest: &[&str]) -> bool {
    match rest {
        ["api", rest @ ..] => {
            let writes = rest.iter().enumerate().any(|(at, word)| {
                let other_method = |m: Option<&&str>| m.is_none_or(|m| *m != "GET");
                matches!(*word, "graphql" | "--field" | "--raw-field" | "--input")
                    || word.starts_with("-f")
                    || word.starts_with("-F")
                    || word.starts_with("--field=")
                    || word.starts_with("--raw-field=")
                    || word.starts_with("--input=")
                    || (matches!(*word, "-X" | "--method") && other_method(rest.get(at + 1)))
                    || word
                        .strip_prefix("--method=")
                        .or_else(|| word.strip_prefix("-X").filter(|m| !m.is_empty()))
                        .is_some_and(|m| m != "GET")
            });
            !writes
        }
        ["auth", "status"] => true,
        [noun, verb, ..] => {
            matches!(
                *noun,
                "pr" | "issue" | "run" | "repo" | "release" | "workflow"
            ) && matches!(*verb, "view" | "list" | "status" | "checks" | "diff")
        }
        _ => false,
    }
}

/// The words of each command in a shell line, quotes taken off. `None` when the line writes a
/// file or runs a command inside another, which a list of words would not show.
fn commands(line: &str) -> Option<Vec<Vec<String>>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    let (mut command, mut word, mut quoted) = (Vec::new(), String::new(), false);
    let mut chars = line.chars().peekable();
    let end_word = |command: &mut Vec<String>, word: &mut String, quoted: &mut bool| {
        if !word.is_empty() || *quoted {
            command.push(std::mem::take(word));
        }
        *quoted = false;
    };
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                quoted = true;
                loop {
                    match chars.next()? {
                        '\'' => break,
                        c => word.push(c),
                    }
                }
            }
            '"' => {
                quoted = true;
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => word.push(chars.next()?),
                        '`' => return None,
                        '$' if chars.peek() == Some(&'(') => return None,
                        c => word.push(c),
                    }
                }
            }
            '\\' => word.extend(chars.next().filter(|c| *c != '\n')),
            '`' => return None,
            '$' if chars.peek() == Some(&'(') => return None,
            '<' => return None,
            '#' if word.is_empty() && !quoted => while chars.next_if(|c| *c != '\n').is_some() {},
            '>' => {
                // `2>&1` and `>/dev/null` write nothing.
                while chars.next_if(|c| matches!(c, '>' | ' ')).is_some() {}
                if chars.next_if_eq(&'&').is_some() {
                    while chars.next_if(char::is_ascii_digit).is_some() {}
                } else {
                    let mut to = String::new();
                    while let Some(c) = chars.next_if(|c| !" ;|&\n)".contains(*c)) {
                        to.push(c);
                    }
                    if to != "/dev/null" {
                        return None;
                    }
                }
                // The stream number in front of it is no word of the command.
                if word.chars().all(|c| c.is_ascii_digit() || c == '&') {
                    word.clear();
                }
            }
            '&' if chars.peek() == Some(&'>') => {}
            ';' | '|' | '&' | '\n' | '(' | ')' => {
                end_word(&mut command, &mut word, &mut quoted);
                if !command.is_empty() {
                    out.push(std::mem::take(&mut command));
                }
            }
            c if c.is_whitespace() => end_word(&mut command, &mut word, &mut quoted),
            c => word.push(c),
        }
    }
    end_word(&mut command, &mut word, &mut quoted);
    if !command.is_empty() {
        out.push(command);
    }
    Some(out)
}

#[cfg(test)]
mod tests;
