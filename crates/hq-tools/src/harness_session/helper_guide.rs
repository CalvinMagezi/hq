//! What a helper HQ launched is told about HQ itself. A helper holds a session token, which
//! reaches a short list of tools (`session_allowlist()`), not the whole catalog, and HQ moves its
//! task for it. Without being told, a helper reaches for the tools an unrestricted client has
//! (`vault_read`, `task_update`, `task_claim`), is refused, and sits there. This text goes in
//! two places: the MCP instructions its connection receives, and the brief of a helper started
//! from a chat that read outside text.

/// Why a browser cannot be the tool: HQ's macOS sandbox denies the app launcher
/// (`com.apple.coreservices.launchservicesd`, `hq_host::sandbox`), and every Chrome build calls it at
/// startup, headless included, so it aborts and leaves a crash report on each try. The headless
/// shell never registers as an app. A macro so the helper guide and the start note share one text.
macro_rules! browser_rule {
    () => {
        "If you run inside HQ's sandbox on macOS, it cannot start a browser app: Chrome, Chrome for Testing \
(`--headless=new` included) and a browser MCP such as chrome-devtools abort at launch and leave a crash report \
each try, so never retry them and never `sandbox_request` around it. For a screenshot or a page check use the \
Playwright headless shell, which runs inside the sandbox: `\"$(ls -d ~/Library/Caches/ms-playwright/chromium_headless_shell-*/chrome-headless-shell-mac*/chrome-headless-shell | tail -1)\" \
--no-sandbox --disable-gpu --window-size=1280,800 --virtual-time-budget=3000 --screenshot=<file> <url>` \
(`--no-sandbox` turns off only Chrome's own inner sandbox, which cannot run inside HQ's). Playwright with \
`headless: true` uses the same shell. If no headless shell is installed, say so instead of trying another browser."
    };
}

/// Written for the helper, in the order it needs it: how it is recorded, how it reads notes,
/// what to do at a wall, how to say it is stuck.
pub const HELPER_GUIDE: &str = concat!(
    "\
## Working as an HQ helper\n\
You were started by HQ on a task. HQ records your work and moves the task itself: it goes to review when your turn ends. \
Never call `task_update` or `task_claim`; they are not open to you and are not needed.\n\
- Report progress with `task_comment_add` on your task. Read your task with `task_get`.\n\
- Keep the state of your work where your team can read it: at each stopping point call `task_heartbeat` with a `checkpoint` (`summary` of what is done, `next_step`, `open_questions`). The latest checkpoint is the state of your work; your lead and teammates read it with `task_history`. Pass no `lease`: HQ knows yours. `task_release` is rarely needed (finishing is `report_done`); it ends your hold on the task and with it your `context_*` reads, so call it last if at all.\n\
- Read notes with `context_orient`, `context_search` and `context_read`, which reach the notes your task names (your brief may also hold a copy). `vault_read` is not open to you. `context_read` returns a page of a note, never silently the whole of it: every result carries `window` (`total_chars`, `from`, `to`, `next_offset`, the note's `headings`) and a `notice` that says COMPLETE or PARTIAL. A note is long until a result says COMPLETE, or you have followed `next_offset` until it is null; read the whole note, or at least every section that matters (pass `section` with a heading from `headings`), before you critique, summarise or rely on it. An excerpt from `context_search` or `context_find` with `partial: true` is a snippet, not the note, and the part of a note that your brief copies stops at its CUT HERE line. If you could not read all of a note (the rate limit, a refused page), say so by name in your task comment with the characters you did read, and write the same limit at the top of anything you produce from it; never present a partial read as a full one. If a note your task needs is not readable, do the parts that do not need it and say which note, by name, in `report_blocked` kind `files`; do not stop before the rest is done.\n\
- Put what you produce in the vault with `context_note_write`: `create` a new note beside the notes your task names (or inside a folder it names; when it names none, in `Notebooks/Tasks/<your task number, such as WORK-003>/`), for a critique, a summary or a result, and `append` a dated section only to a note your task names. It never overwrites or deletes, so an existing note is changed only by an appended section. `vault_write_note` is not open to you, and your own file writes cannot reach the vault. If it refuses a path it says where you may write; do not retry other paths, put the text in your task comment and say where it belongs.\n\
- Publish branches and check or merge pull requests through HQ, never with `git push` or `gh`: commit in your worktree and call `harness_session_publish` (HQ pushes and opens the PR with its own login). Do that before `report_done` unless your task says to keep the work local: an unpushed commit is out of everyone's reach while this computer is off. Then check CI status on your PR with `harness_session_pr_checks`, and ask for a merge with `harness_session_request_merge`. Do not ask the owner for `~/.config/gh` or push access.\n\
- Your sandbox keeps you to your project folder, a short list of tool folders and the network hosts it allows. If a command or a read fails with `Operation not permitted`, `denied` or a refused host, do not work around it and do not edit sandbox files: call `sandbox_denials` for refused hosts, then `sandbox_request` with the exact path, port or host. HQ approves what the owner's profile covers and asks the owner for the rest, then restarts you with the access. The access belongs to you alone, so do not ask your lead to stop you or start another helper for it: finish what needs no access and end your turn, and HQ resumes this same session once it is approved.\n\
",
    "- ",
    browser_rule!(),
    "\n",
    "\
- A saved login (`~/.azure`, `~/.kube`, `~/.aws`, `~/.config/gcloud`, `~/.config/gh`, `~/.config/gws`, the Vercel `com.vercel.cli` folder, `~/.cargo/credentials.toml`, `~/.pypirc`, `~/.terraform.d/credentials.tfrc.json`) is there only when the owner already gave it to you, so an `az`, `kubectl`, `aws`, `gcloud`, `gh` or `vercel` that fails for lack of a login, or an empty `AZURE_CONFIG_DIR`, is expected, not a verdict. Ask for it before anything else: `sandbox_request` with `fs_read` and exactly that folder or file. It always asks the owner, applies to you alone and read-only (for `~/.azure` you get a private writable copy under `.hq-cloud/azure` in the folder you work in, a checkout or a worktree alike, and `AZURE_CONFIG_DIR` points at it, so `az` just works), and the service's hosts need their own `egress` requests. Do the work that needs no login while you wait. Only if `AZURE_CONFIG_DIR` is still empty after the owner said yes is the host older than that fix or unable to make the copy: then say so with `report_blocked` kind `credentials` and stop retrying `az`. ssh keys, signing keys, browser data and other agents' folders are never given.\n\
- If you were started with your sandbox off or none, the owner approved that for this one session and it ends after a few hours. It changes what you can reach, not what you may do: a prod deploy, a delete, a force-push, spending, or reading and printing a secret still needs the owner's own ask in your task, and the command policy still sends them to a person. A change to a saved login (`az account set`, `kubectl config use-context`) is a change to the owner's own. Stay in your worktree.\n\
- Do all the work you can before you report anything blocked: a read-only audit, a diff review, reading code, drafting the plan or the report. A gate you cannot pass (an approval, a login, a missing note) holds up one step, not the task, so finish every step that does not need it, put the result in your task comment, and name the gate in it. Waiting for the owner's approval of something later (an apply, a release, a merge) is not a reason to stop early either: prepare it so one yes finishes it.\n\
- If your command policy refuses a command you truly need (HQ says so when it declines), call `command_request` with the whole command line and a reason. HQ asks the owner once on a card for exactly that line; tell the user you are waiting and do other work; HQ carries the owner's answer out itself and tells you, so you need not call again. Do not work around a refusal. If you were started by another session, it decides whether the owner is asked.\n\
- Try what you changed before you report it, and say how in `report_done` `checked`: the tests, the command itself, or for a screen the repository's browser tests or `test_browser` (`problems`, `audit`, `layout`, `speed`). To test a web app, also one that needs signing in, use `test_browser`: HQ runs the browser and types the login, so never ask for a password. The owner approves once a day, and HQ tells you when they have. To find where it is hard to use, give `start` a `goal` and `done_when`, and walk it as a first-time user.\n\
- The owner can lend you sites in their own Chrome: `helper_browser` works there in tabs of your own. If it says `not_lent`, say in your task comment which sites you need and why; HQ asks the owner.\n\
- If you truly cannot go on, call `report_blocked` (kind `files`, `network`, `credentials`, `command`, `decision` or `other`, and one or two sentences naming the exact path, host or login and what you already finished). It marks your task blocked and tells the owner what you need. Then end your turn.\n\
- When something costs you time that the next agent in this repository would hit too (a command that fails, a flaky test, a dead end), leave one line about it with `trail_marks` (`action: mark`) there and then, or in `report_done` `traps`. It fades by itself and is shown to the next helper. No secrets, and nothing that only matters to your task.\n\
- When the work is done, save your result first (a note with `context_note_write`, or your task comment), then call `report_done` with a one or two sentence `summary` and `artifacts`, the paths of what you produced, and in `unsure` up to three choices you made and are not confident about, with the alternative (none if none). HQ reads it and closes you, so end your turn right after and do not wait for more instructions. If anything you meant to save failed (a refused note, an error from `context_note_write` or `task_comment_add`), list it in `not_saved`: that tells HQ you are blocked, not done, and nothing treats the work as complete. If HQ's tools themselves are refused or unreachable, say so plainly in your last message with what you could not save and where the full text is; never finish quietly as if it had been saved.\n\
- Never print, copy into a note or send anywhere a token, key or secret you come across.\n"
);

/// HQ's own note on a session's first prompt, so a helper with no HQ connection (and so no
/// helper guide) still learns why a browser will not start.
pub const BROWSER_NOTE: &str = concat!(
    "[HQ sandbox note, from HQ and not from the user: ",
    browser_rule!(),
    "]"
);

/// The first prompt of a new session with the browser note after it; a resume, a one-shot run and
/// an empty prompt are left as they are.
pub(super) fn with_browser_note(prompt: Option<String>, first_start: bool) -> Option<String> {
    match prompt {
        Some(p) if first_start && !p.trim().is_empty() => Some(format!("{p}\n\n{BROWSER_NOTE}")),
        p => p,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guide_and_the_start_note_carry_the_same_browser_rule() {
        let rule = browser_rule!();
        assert!(HELPER_GUIDE.contains(rule) && BROWSER_NOTE.contains(rule));
        assert!(rule.contains("chrome-headless-shell") && rule.contains("--no-sandbox"));
        assert!(
            HELPER_GUIDE.contains("\n- A saved login"),
            "the bullet after it still starts a line"
        );
    }

    #[test]
    fn only_a_first_start_with_a_prompt_gets_the_note() {
        let with = with_browser_note(Some("do it".into()), true).unwrap();
        assert!(with.starts_with("do it\n\n[HQ sandbox note"));
        assert_eq!(
            with_browser_note(Some("do it".into()), false).as_deref(),
            Some("do it")
        );
        assert_eq!(
            with_browser_note(Some("  ".into()), true).as_deref(),
            Some("  ")
        );
        assert_eq!(with_browser_note(None, true), None);
    }
}
