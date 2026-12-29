//! What a command does, in plain words, for the person asked to allow it.
//!
//! It is read from the words of the command alone, with a fixed set of sentences: nothing a model
//! or a web page wrote can add one. The only text taken from the command is a name (a file, a
//! repository, a branch, a site), and only when it has no spaces, so it cannot read as a sentence.
//!
//! The rule that keeps it honest: what is not recognised is said to be not recognised. "It only
//! reads" is printed only when every part of the command was recognised as a read.

mod programs;
mod shell;

#[cfg(test)]
mod tests;

/// Whether the command can change anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// Every part is a known read.
    OnlyLooks,
    /// It changes, sends or runs something, and the lines say what.
    Acts,
    /// Some part of it could not be read. The exact command is what to check.
    Unsure,
}

/// A command in plain words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plain {
    /// Fits after "HQ wants to" and before "on <computer>": "read a file".
    pub headline: String,
    /// One sentence for each thing it does, in order, without repeats.
    pub lines: Vec<String>,
    pub effect: Effect,
}

pub const ONLY_READS: &str = "It only reads. Nothing is changed.";
pub const NOT_SURE: &str = "HQ cannot tell everything this does. Check the exact command.";

/// Reads shown one by one; past this they are counted. A change is never folded away.
const SHOWN_READS: usize = 5;

impl Plain {
    /// The lines and, where there is one, the closing line about what can change.
    pub fn text(&self) -> String {
        let mut lines = self.lines.clone();
        match self.effect {
            Effect::OnlyLooks => lines.push(ONLY_READS.into()),
            Effect::Unsure => lines.push(NOT_SURE.into()),
            Effect::Acts => {}
        }
        lines.join("\n")
    }
}

/// How much one part matters: a headline names the highest.
pub(crate) mod rank {
    pub const LOOK: u8 = 10;
    pub const OPEN: u8 = 20;
    pub const RUN_CODE: u8 = 30;
    pub const FETCH: u8 = 35;
    pub const CHANGE: u8 = 40;
    pub const INSTALL: u8 = 50;
    pub const OTHER_MACHINE: u8 = 60;
    pub const SEND: u8 = 70;
    pub const SECRETS: u8 = 75;
    pub const DELETE: u8 = 80;
    pub const ADMIN: u8 = 90;
}

/// One thing a command does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Act {
    pub headline: String,
    pub sentence: String,
    pub rank: u8,
    /// False when this part could not be read through.
    pub sure: bool,
}

/// What the words of a command do. `argv` is the command as it runs: a shell given a line is read
/// into the commands the line holds.
pub fn describe(argv: &[String]) -> Plain {
    let words: Vec<&str> = argv.iter().map(String::as_str).collect();
    let (acts, sure) = match shell::line_of(&words) {
        Some(line) => shell::read(line, 0),
        None => (programs::read(&words), true),
    };
    compose(acts, sure)
}

/// What a line typed to a shell does (`cd app && git status`).
pub fn describe_line(line: &str) -> Plain {
    let (acts, sure) = shell::read(line, 0);
    compose(acts, sure)
}

fn compose(acts: Vec<Act>, sure: bool) -> Plain {
    let sure = sure && acts.iter().all(|a| a.sure);
    let looks_only = acts.iter().all(|a| a.rank == rank::LOOK);
    let effect = match (sure, looks_only) {
        (false, _) => Effect::Unsure,
        (true, true) => Effect::OnlyLooks,
        (true, false) => Effect::Acts,
    };
    let headline = headline(&acts, sure);

    let mut lines: Vec<String> = Vec::new();
    let mut reads = 0;
    let mut folded = 0;
    for act in &acts {
        if lines.contains(&act.sentence) {
            continue;
        }
        if act.rank == rank::LOOK && act.sure {
            if reads == SHOWN_READS {
                folded += 1;
                continue;
            }
            reads += 1;
        }
        lines.push(act.sentence.clone());
    }
    if folded > 0 {
        lines.push(format!("Reads {folded} more things."));
    }
    if lines.is_empty() {
        lines.push(if sure {
            "Prints some text.".into()
        } else {
            "Runs a script.".into()
        });
    }
    Plain {
        headline,
        lines,
        effect,
    }
}

fn headline(acts: &[Act], sure: bool) -> String {
    // The first of the highest rank, so the order of the command decides a tie.
    let Some(top) = acts
        .iter()
        .reduce(|best, a| if a.rank > best.rank { a } else { best })
    else {
        return if sure {
            "print some text"
        } else {
            "run a script"
        }
        .into();
    };
    if top.rank == rank::LOOK {
        if !sure {
            return "run a script".into();
        }
        if acts.iter().all(|a| a.headline == top.headline) {
            return top.headline.clone();
        }
        return if acts.iter().all(|a| a.headline == programs::CHECK_GITHUB) {
            programs::CHECK_GITHUB.into()
        } else {
            "look something up".into()
        };
    }
    let more = acts
        .iter()
        .any(|a| a.rank > rank::LOOK && a.headline != top.headline)
        || (!sure && top.sure);
    if more {
        format!("{} and more", top.headline)
    } else {
        top.headline.clone()
    }
}
