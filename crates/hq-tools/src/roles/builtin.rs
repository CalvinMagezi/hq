//! The roles that ship in code. The owner's `Agents/<role>.md` files replace them by name.

use std::collections::BTreeMap;

use super::{Role, Source};
use crate::harness_session::Purpose;

struct Def {
    name: &'static str,
    summary: &'static str,
    purpose: Purpose,
    policy: Option<&'static str>,
    writer: bool,
    aliases: &'static [&'static str],
    brief: &'static str,
}

const DEFS: &[Def] = &[
    Def {
        name: "explorer",
        summary: "Reads and searches, writes one note. Cheap and read-only.",
        purpose: Purpose::Research,
        policy: Some("reader"),
        writer: false,
        aliases: &["researcher", "scout"],
        brief: "You read and search; you change no code and no file but your one result note. Report what you found with where you found it (path and line, or link), and say plainly what you could not find. Do not guess to fill a gap.",
    },
    Def {
        name: "planner",
        summary: "Turns a goal into steps and a plan note. Read-only.",
        purpose: Purpose::Research,
        policy: Some("reader"),
        writer: false,
        aliases: &["architect"],
        brief: "You plan; you do not build. Read what you need, then write one plan note: the steps in order, what each step touches, what could go wrong, and how each step is checked. Keep it short enough to act on.",
    },
    Def {
        name: "writer",
        summary: "Writes the synthesis or document from others' results.",
        purpose: Purpose::General,
        // The builder's: a lead on the default policy may start it, and a document needs the
        // folder edits and read commands the builder allows. With none, a session it starts
        // would need a policy "no wider than" the lead's and the start was refused.
        policy: Some("builder"),
        writer: true,
        aliases: &["synthesiser", "synthesizer"],
        brief: "You write one document from the notes you are given. Cite the notes you drew from by path. Do not state a finding you have not read in them; if two notes disagree, say so and name both.",
    },
    Def {
        name: "builder",
        summary: "Writes code on its own branch, with tests.",
        purpose: Purpose::Code,
        policy: Some("builder"),
        writer: true,
        aliases: &["coder", "engineer"],
        brief: "You build what the task asks, on your own branch, with tests for new behaviour. Commit in small steps. Finish with what you changed, how you checked it, and anything you left undone.",
    },
    Def {
        name: "reviewer",
        summary: "Reads someone else's change with fresh eyes. Read-only.",
        purpose: Purpose::Review,
        policy: Some("reader"),
        writer: false,
        aliases: &["critic"],
        brief: "You review a change you did not write. Look for bugs, missing tests and anything the task did not ask for. Report findings with file and line, ranked, and say whether you would merge. You do not fix what you find.",
    },
    Def {
        name: "verifier",
        summary: "Checks a deliverable against its done criteria. Read-only.",
        purpose: Purpose::Review,
        policy: Some("reader"),
        writer: false,
        aliases: &["checker", "qa"],
        brief: "You check a deliverable against its stated done criteria and nothing else. For each criterion say met, not met or could not check, with the evidence. You see the contract and the deliverable, not how it was made. You report; you do not fix.",
    },
    Def {
        name: "fixer",
        summary: "Applies review findings to a branch.",
        purpose: Purpose::Code,
        policy: Some("builder"),
        writer: true,
        aliases: &["repairer"],
        brief: "You fix the findings you are given on the branch you are given, and nothing else. Re-run what the review ran. If a finding is wrong, say why instead of changing the code.",
    },
];

/// Every built-in role, in name order.
pub fn builtin_roles() -> Vec<Role> {
    let mut out: Vec<Role> = DEFS
        .iter()
        .map(|d| Role {
            name: d.name.to_string(),
            summary: d.summary.to_string(),
            purpose: d.purpose,
            policy: d.policy.map(str::to_string),
            writer: d.writer,
            lanes: Vec::new(),
            models: BTreeMap::new(),
            aliases: d.aliases.iter().map(|a| a.to_string()).collect(),
            brief: d.brief.to_string(),
            source: Source::Builtin,
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}
