//! What a helper HQ launched is told about HQ itself. A helper holds a session token, which
//! reaches a short list of tools (`SESSION_ALLOWLIST`), not the whole catalog, and HQ moves its
//! task for it. Without being told, a helper reaches for the tools an unrestricted client has
//! (`vault_read`, `task_update`, `task_release`), is refused, and sits there. This text goes in
//! two places: the MCP instructions its connection receives, and the brief of a helper started
//! from a chat that read outside text.

/// Written for the helper, in the order it needs it: how it is recorded, how it reads notes,
/// what to do at a wall, how to say it is stuck.
pub const HELPER_GUIDE: &str = "\
## Working as an HQ helper\n\
You were started by HQ on a task. HQ records your work and moves the task itself: it goes to review when your turn ends. \
Never call `task_update`, `task_release` or `task_claim`; they are not open to you and are not needed.\n\
- Report progress with `task_comment_add` on your task. Read your task with `task_get`.\n\
- Read notes with `context_orient`, `context_search` and `context_read`, which reach the notes your task names (a note it names is also copied into your brief). `vault_read` is not open to you. If a note your task needs is not readable, do the parts that do not need it and say which note, by name, in `report_blocked` kind `files`; do not stop before the rest is done.\n\
- Your sandbox keeps you to your project folder, a short list of tool folders and the network hosts it allows. If a command or a read fails with `Operation not permitted`, `denied` or a refused host, do not work around it and do not edit sandbox files: call `sandbox_denials` for refused hosts, then `sandbox_request` with the exact path, port or host. HQ approves what the owner's profile covers and asks the owner for the rest, then restarts you with the access.\n\
- A saved login (`~/.azure`, `~/.kube`, `~/.aws`, `~/.config/gcloud`, `~/.config/gh`) is there only when the owner already gave it to you, so an `az`, `kubectl`, `aws`, `gcloud` or `gh` that fails for lack of a login, or an empty `AZURE_CONFIG_DIR`, is expected, not a verdict. Ask for it before anything else: `sandbox_request` with `fs_read` and exactly that folder. It always asks the owner, applies to you alone and read-only (for `~/.azure` you get a private writable copy under `.hq-cloud/azure` in the folder you work in, a checkout or a worktree alike, and `AZURE_CONFIG_DIR` points at it, so `az` just works), and the service's hosts need their own `egress` requests. Do the work that needs no login while you wait. Only if `AZURE_CONFIG_DIR` is still empty after the owner said yes is the host older than that fix or unable to make the copy: then say so with `report_blocked` kind `credentials` and stop retrying `az`. ssh keys, signing keys and other agents' folders are never given.\n\
- Do all the work you can before you report anything blocked: a read-only audit, a diff review, reading code, drafting the plan or the report. A gate you cannot pass (an approval, a login, a missing note) holds up one step, not the task, so finish every step that does not need it, put the result in your task comment, and name the gate in it. Waiting for the owner's approval of something later (an apply, a release, a merge) is not a reason to stop early either: prepare it so one yes finishes it.\n\
- If you truly cannot go on, call `report_blocked` (kind `files`, `network`, `credentials`, `command`, `decision` or `other`, and one or two sentences naming the exact path, host or login and what you already finished). It marks your task blocked and tells the owner what you need. Then end your turn.\n\
- Never print, copy into a note or send anywhere a token, key or secret you come across.\n";
