//! What a night test helper is told. Built here from fixed words and the listed repository's name:
//! nothing a model or a web page wrote goes into it.

use super::Kind;

/// The repository's own name, for a folder and a label.
pub fn short_name(repo: &str) -> &str {
    repo.rsplit('/').next().unwrap_or(repo)
}

pub fn prompt(repo: &str, kind: Kind) -> String {
    let name = short_name(repo);
    let task = match kind {
        Kind::BreakIn => {
            "Attack it. Read the code for the ways in (network, files, commands, anything that reads \
             outside text), then try them against your own running copy. Spend your time on what \
             changed most recently."
        }
        Kind::Use => {
            "Use it as a person would, with no knowledge of the code: install it from the README, \
             start it, do its main tasks, make mistakes on purpose and try it with a slow and a \
             lost connection. For a web page use a phone-sized window."
        }
        Kind::Checks => {
            "Run every check the repository documents (format, lint, tests, then the release \
             build) on the default branch. A failure you can trace to this computer and not to \
             the code, or to your own sandbox, is `unclear`. If the repository has \
             scripts/device-bench.sh and this computer is a Mac, run it too: it tests on macOS \
             and walks a separate test copy of the app on a plugged-in phone, skipping one in \
             use. Nothing else may touch a phone."
        }
    };
    let criteria = kind
        .criteria()
        .iter()
        .map(|(_, text)| format!("- {text}"))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "You are testing {repo} overnight. Nobody is awake to answer you, so never wait for an \
         answer.\n\n\
         Your copy: clone https://github.com/{repo} into ~/hq-night/{name}, or bring the copy \
         already there up to date with the default branch and discard any change in it. Use this \
         folder and no other checkout of the project on this computer. If you cannot write there, \
         clone into the folder you started in. Check free disk space first and stop if there is \
         less than 20 GB.\n\n\
         The task: {task}\n\n\
         Limits. Run the project with a temporary HOME and data you made up. Never use a real \
         running copy of it, a live server, its real data, a connected phone or device, or anyone's \
         account. Never push, publish, open a pull request or an issue, send a message or fix \
         anything: you only report. Install nothing for the whole computer. Stop every program you \
         started before you finish.\n\n\
         Report. Your last step is the HQ tool `report_review` (through `hq_call`), once, within \
         two and a half hours, even if you are not finished. Give one entry in `criteria` for each \
         line below, copying its text exactly, with result `pass`, `fail` or `unclear`. Use `fail` \
         only for a fault you made happen yourself; then the first line of `note` names the fault \
         and the rest says how to make it happen again. Use `unclear` for anything you did not try. \
         Never put a secret or a token in the report.\n\n\
         {criteria}"
    )
}
