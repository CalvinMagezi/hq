//! A shell line read for its words, to be described. This is not the reader that decides what may
//! run without a card (`hq-tools`' `walk_away::shell`, which refuses anything it cannot be certain
//! of). This one reads on past what it cannot follow, so the commands around it are still named,
//! and reports that it was not sure.

use super::{Act, programs};

/// A line inside a line inside a line is not followed.
const MAX_DEPTH: usize = 2;
/// Past this many commands the rest is not read, and the reading is unsure.
const MAX_SEGMENTS: usize = 40;

/// Variable names that change which program runs or what it does.
const RISKY_NAMES: &[&str] = &[
    "PATH", "IFS", "HOME", "SHELL", "ENV", "BASH_ENV", "ZDOTDIR", "PAGER", "EDITOR", "VISUAL",
];
const RISKY_PREFIXES: &[&str] = &["GIT_", "LD_", "DYLD_", "SSH_", "NPM_CONFIG_", "CARGO_"];
/// Settings a command may start with that only change how it talks.
const PLAIN_SETTINGS: &[&str] = &[
    "CI",
    "NODE_ENV",
    "RUST_BACKTRACE",
    "RUST_LOG",
    "CARGO_TERM_COLOR",
    "CARGO_INCREMENTAL",
    "FORCE_COLOR",
    "NO_COLOR",
    "TZ",
    "LANG",
    "LC_ALL",
    "GH_PAGER",
];

/// The line a shell was given, when `argv` is a shell given one.
pub(super) fn line_of<'a>(argv: &[&'a str]) -> Option<&'a str> {
    let (program, rest) = argv.split_first()?;
    let program = program
        .strip_prefix("/bin/")
        .or_else(|| program.strip_prefix("/usr/bin/"))
        .unwrap_or(program);
    if !matches!(program, "sh" | "bash" | "zsh" | "dash") {
        return None;
    }
    let at = rest.iter().position(|w| {
        w.strip_prefix('-')
            .is_some_and(|f| !f.starts_with('-') && f.ends_with('c'))
    })?;
    // Only plain shell switches before `-c`, and nothing after the line but its own name.
    if !rest[..at].iter().all(|w| matches!(*w, "-l" | "-e" | "-u")) {
        return None;
    }
    rest.get(at + 1).copied()
}

#[derive(Debug, Default, Clone)]
struct Word {
    text: String,
    /// Holds a variable.
    expands: bool,
    /// A variable outside quotes, which may become several words.
    loose: bool,
}

#[derive(Debug, Default)]
struct Segment {
    words: Vec<Word>,
    writes: Vec<Word>,
}

struct Split {
    segments: Vec<Segment>,
    sure: bool,
}

/// The acts of `line`, and whether all of it was followed.
pub(super) fn read(line: &str, depth: usize) -> (Vec<Act>, bool) {
    let Split { segments, mut sure } = split(line);
    let mut acts = Vec::new();
    // Variables whose every value is written in the line and cannot be read as a flag.
    let mut known: Vec<String> = vec!["HOME".into(), "PWD".into()];
    if segments.len() > MAX_SEGMENTS {
        sure = false;
    }
    for segment in segments.into_iter().take(MAX_SEGMENTS) {
        let mut words = segment.words.as_slice();
        while let Some(first) = words.first() {
            match first.text.as_str() {
                "do" | "then" | "else" | "elif" | "if" | "while" | "until" | "!" | "{" | "}"
                | "done" | "fi" => words = &words[1..],
                _ => break,
            }
        }
        match words.first().map(|w| w.text.as_str()) {
            Some("for") => {
                match (words.get(1), words.get(2).map(|w| w.text.as_str())) {
                    (Some(name), Some("in")) if words[3..].iter().all(|w| harmless(w, &known)) => {
                        known.push(name.text.clone());
                    }
                    _ => sure = false,
                }
                continue;
            }
            Some("case" | "function" | "select") => {
                sure = false;
                continue;
            }
            _ => {}
        }
        // Settings and assignments in front.
        let mut settings: Vec<(&str, Word)> = Vec::new();
        while let Some((name, value)) = words.first().and_then(assignment) {
            settings.push((name, value));
            words = &words[1..];
        }
        for (name, value) in &settings {
            if RISKY_NAMES.contains(name) || RISKY_PREFIXES.iter().any(|p| name.starts_with(p)) {
                if !PLAIN_SETTINGS.contains(name) {
                    sure = false;
                }
            } else if !words.is_empty() && !PLAIN_SETTINGS.contains(name) {
                sure = false;
            }
            if words.is_empty() && harmless(value, &known) {
                known.push((*name).to_string());
            } else if words.is_empty() {
                known.retain(|k| k != name);
            }
        }
        // A variable that could be anything may turn a read into something else.
        for word in words {
            if word.loose || (word.expands && !variables(&word.text).all(|v| known.contains(&v))) {
                sure = false;
            }
        }
        for target in &segment.writes {
            acts.push(programs::writes_file(&target.text));
        }
        let argv: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
        let Some(program) = argv.first() else {
            continue;
        };
        if words[0].expands {
            sure = false;
            acts.push(programs::unnamed());
            continue;
        }
        if let Some(inner) = line_of(&argv) {
            if depth < MAX_DEPTH {
                let (more, inner_sure) = read(inner, depth + 1);
                acts.extend(more);
                sure &= inner_sure;
            } else {
                sure = false;
            }
            continue;
        }
        match *program {
            // A shell can run code written inside what these are given, even in quotes.
            "printf" | "test" | "[" | "[["
                if argv[1..]
                    .iter()
                    .any(|w| w.contains("$(") || w.contains('`')) =>
            {
                sure = false;
                acts.push(programs::hidden_code());
            }
            // They move about or speak, and do nothing else.
            "cd" | "echo" | "printf" | "true" | "false" | ":" | "exit" | "return" | "break"
            | "continue" | "test" | "[" | "[[" | "set" | "wait" | "shift" | "sleep" => {}
            "export" | "local" | "readonly" | "declare" | "unset" => {
                if argv[1..].iter().any(|w| {
                    let name = w.split('=').next().unwrap_or(w);
                    RISKY_NAMES.contains(&name)
                        || RISKY_PREFIXES.iter().any(|p| name.starts_with(p))
                }) {
                    sure = false;
                }
            }
            "eval" | "source" | "." | "exec" | "trap" | "alias" => {
                sure = false;
                acts.push(programs::hidden_code());
            }
            _ => acts.extend(programs::read(&argv)),
        }
    }
    (acts, sure)
}

/// A value written in the line that cannot be taken for a flag.
fn harmless(word: &Word, known: &[String]) -> bool {
    !word.text.starts_with('-') && variables(&word.text).all(|v| known.contains(&v))
}

/// The names of the variables in `text`. A form other than `$name` or `${name}` gives the name
/// `?`, which nothing sets.
fn variables(text: &str) -> impl Iterator<Item = String> + '_ {
    text.match_indices('$').map(move |(at, _)| {
        let rest = &text[at + 1..];
        let (braced, rest) = match rest.strip_prefix('{') {
            Some(r) => (true, r),
            None => (false, rest),
        };
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if name.is_empty() || (braced && !rest[name.len()..].starts_with('}')) {
            "?".to_string()
        } else {
            name
        }
    })
}

fn assignment(word: &Word) -> Option<(&str, Word)> {
    let (name, value) = word.text.split_once('=')?;
    let ok = name
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    ok.then(|| {
        (
            name,
            Word {
                text: value.to_string(),
                ..word.clone()
            },
        )
    })
}

#[derive(Default)]
struct Reader {
    segments: Vec<Segment>,
    segment: Segment,
    word: Option<Word>,
    /// The next word is where output goes, or where input comes from.
    redirect: Option<bool>,
}

impl Reader {
    fn push(&mut self, c: char) {
        self.word.get_or_insert_default().text.push(c);
    }

    fn end_word(&mut self) {
        let Some(word) = self.word.take() else {
            return;
        };
        match self.redirect.take() {
            Some(true) if word.text != "/dev/null" => self.segment.writes.push(word),
            Some(_) => {}
            None => self.segment.words.push(word),
        }
    }

    fn end_segment(&mut self) {
        self.end_word();
        self.redirect = None;
        let segment = std::mem::take(&mut self.segment);
        if !segment.words.is_empty() || !segment.writes.is_empty() {
            self.segments.push(segment);
        }
    }
}

fn split(line: &str) -> Split {
    let chars: Vec<char> = line.chars().collect();
    let mut r = Reader::default();
    let mut sure = true;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        match c {
            '\'' => {
                let end = (i + 1..chars.len()).find(|j| chars[*j] == '\'');
                sure &= end.is_some();
                let end = end.unwrap_or(chars.len());
                let word = r.word.get_or_insert_default();
                word.text.extend(&chars[i + 1..end]);
                i = end;
            }
            '"' => {
                r.word.get_or_insert_default();
                i += 1;
                loop {
                    let Some(&q) = chars.get(i) else {
                        sure = false;
                        break;
                    };
                    match q {
                        '"' => break,
                        '\\' if chars.get(i + 1).is_some_and(|n| "\"\\$`".contains(*n)) => {
                            i += 1;
                            r.push(chars[i]);
                        }
                        '`' => sure = false,
                        '$' => {
                            sure &= chars.get(i + 1) != Some(&'(');
                            r.word.get_or_insert_default().expands = true;
                            r.push('$');
                        }
                        _ => r.push(q),
                    }
                    i += 1;
                }
            }
            '\\' => {
                if let Some(n) = next {
                    if n != '\n' {
                        r.push(n);
                    }
                    i += 1;
                }
            }
            ' ' | '\t' => r.end_word(),
            '#' if r.word.is_none() => {
                while chars.get(i + 1).is_some_and(|n| *n != '\n') {
                    i += 1;
                }
            }
            ';' | '\n' | '|' => r.end_segment(),
            '&' => {
                if next == Some('&') {
                    i += 1;
                } else if next != Some('>') {
                    // Left running behind the rest.
                    sure = false;
                }
                r.end_segment();
            }
            // A subshell or a substitution: what is inside is still named.
            '(' | ')' | '`' => {
                sure = false;
                r.end_segment();
            }
            '$' => {
                if next == Some('(') {
                    sure = false;
                } else {
                    let word = r.word.get_or_insert_default();
                    word.expands = true;
                    word.loose = true;
                    word.text.push('$');
                    if next == Some('{') {
                        word.text.push('{');
                        i += 1;
                    }
                }
            }
            '>' => {
                if r.word.as_ref().is_some_and(|w| {
                    !w.text.is_empty() && w.text.bytes().all(|b| b.is_ascii_digit())
                }) {
                    r.word = None;
                }
                r.end_word();
                if next == Some('>') {
                    i += 1;
                }
                // `>&2` and `2>&1` join one output to another; `>&name` writes a file.
                let joins = chars.get(i + 1) == Some(&'&')
                    && chars
                        .get(i + 2)
                        .is_some_and(|n| n.is_ascii_digit() || *n == '-');
                if joins {
                    i += 2;
                    while chars.get(i + 1).is_some_and(|n| n.is_ascii_digit()) {
                        i += 1;
                    }
                } else {
                    if chars.get(i + 1) == Some(&'&') {
                        i += 1;
                    }
                    r.redirect = Some(true);
                }
            }
            '<' => {
                r.end_word();
                if next == Some('<') {
                    // Text written into the command: the rest of the line is that text.
                    sure = false;
                    break;
                }
                r.redirect = Some(false);
            }
            // Braces and a pattern in a flag are rewritten by the shell before the program sees them.
            '{' | '}'
                if r.word
                    .as_ref()
                    .is_some_and(|w| !w.text.ends_with('$') && !w.expands) =>
            {
                sure = false;
                r.push(c);
            }
            '{' if next.is_some_and(|n| !n.is_whitespace()) => {
                sure = false;
                r.push(c);
            }
            '*' | '?' | '[' if r.word.as_ref().is_some_and(|w| w.text.starts_with('-')) => {
                sure = false;
                r.push(c);
            }
            _ => r.push(c),
        }
        i += 1;
    }
    r.end_segment();
    Split {
        segments: r.segments,
        sure,
    }
}
