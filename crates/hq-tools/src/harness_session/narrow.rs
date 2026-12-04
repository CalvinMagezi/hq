//! A session started after the chat read outside text is started narrowed: the strict sandbox
//! (no credentials, a bounded network), a brief built from the stored task and no free text the
//! model wrote. Only the governance layer around a tool call can ask for it, and a launch can only
//! be narrowed, never widened by it.

use std::future::Future;

tokio::task_local! {
    static NARROWED: ();
}

/// Runs `fut`, and every session it launches, narrowed.
pub async fn scoped<F: Future>(fut: F) -> F::Output {
    NARROWED.scope((), fut).await
}

/// Whether the launch being made is narrowed.
pub fn active() -> bool {
    NARROWED.try_with(|_| ()).is_ok()
}

/// `fut` narrowed if the caller is. The mark belongs to the current task, so anything handed to
/// `tokio::spawn` has to be wrapped in this or it runs wide. Read when called, not when polled.
pub fn carry<F: Future>(fut: F) -> impl Future<Output = F::Output> {
    let narrowed = active();
    async move {
        if narrowed {
            scoped(fut).await
        } else {
            fut.await
        }
    }
}

/// The prompt a narrowed session starts with: the stored task and nothing the model typed, then
/// what the helper needs to know to get unstuck without the chat that started it.
pub(super) fn brief(task_id: &str, goal: &str, notes: &str, has_hq_tools: bool) -> String {
    let guide = match has_hq_tools {
        true => super::HELPER_GUIDE,
        false => NO_TOOLS_GUIDE,
    };
    format!(
        "You were started from HQ task {task_id}. Work only on this task:\n\n{goal}{notes}\n\n\
         The request that started you was withheld because the chat had read outside text. \
         You run under a strict sandbox: no credentials, and only the network hosts it allows.\n\n{guide}"
    )
}

/// Said to the owner's chat when a strict helper started with no HQ connection.
pub(super) const NO_TOOLS_NOTE: &str = "this helper has no connection to HQ's tools (no endpoint is set up for it, or its harness cannot take one), so it cannot call sandbox_request, report_blocked or the context tools. It works with what its brief and its folder hold and says what it could not do in its last message, which HQ reads.";

/// What a strict helper with no HQ connection is told in place of the helper guide. It must not
/// reach for tools it does not have, and must not go looking for another way in.
const NO_TOOLS_GUIDE: &str = "\
## Working as an HQ helper\n\
You were started by HQ on a task, but HQ's tools are not connected to you: there is no `sandbox_request`, `report_blocked`, `task_comment_add` or `context_read` here. \
Do not look for another way to reach HQ, and do not use any other tool or server you find that belongs to the owner; none is meant for you.\n\
- Work from your task and the folder you are in. Put what you produce in files in that folder.\n\
- If a command or a read fails with `Operation not permitted`, `denied` or a refused host, do not work around it and do not edit sandbox files. Finish everything that does not need it, then say in your last message exactly which path, host or login you needed.\n\
- Your last message is read by HQ and passed to the owner: say what you finished, what you could not do and why, and where your output is.\n\
- Never print, copy into a note or send anywhere a token, key or secret you come across.\n";

/// What the caller is told when its own prompt was not typed. It names the two ways to get the
/// rest of the instructions to the helper, both of which the owner sees.
pub(super) fn withheld_note(resuming: bool) -> String {
    let what = match resuming {
        true => "the session was resumed under the strict sandbox and stays under it",
        false => {
            "the helper started under the strict sandbox with only the stored text of its task as its brief"
        }
    };
    format!(
        "this chat has read outside text, so your prompt was not typed; {what}. \
         To give it more, write it into the task (task_update description) before you start the helper, \
         or send it with harness_session_send, which shows the owner the exact text to approve. \
         The helper asks for files, hosts or ports outside its sandbox with sandbox_request, and says it is stuck with report_blocked; \
         the owner answers those requests, not this chat."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn narrowing_holds_inside_the_scope_only() {
        assert!(!active());
        scoped(async { assert!(active()) }).await;
        assert!(!active());
    }

    #[tokio::test]
    async fn narrowing_follows_a_spawned_task_only_when_carried() {
        scoped(async {
            assert!(!tokio::spawn(async { active() }).await.unwrap());
            assert!(tokio::spawn(carry(async { active() })).await.unwrap());
        })
        .await;
        assert!(!tokio::spawn(carry(async { active() })).await.unwrap());
    }

    #[test]
    fn the_brief_carries_the_task_and_says_the_request_was_withheld() {
        let b = brief("tk-1", "Fix the login page", "", true);
        assert!(b.contains("tk-1") && b.contains("Fix the login page") && b.contains("withheld"));
    }

    #[test]
    fn the_brief_tells_the_helper_how_to_get_unstuck() {
        let b = brief("tk-1", "Fix the login page", "", true);
        for tool in [
            "sandbox_request",
            "sandbox_denials",
            "report_blocked",
            "context_read",
        ] {
            assert!(b.contains(tool), "{tool}");
        }
        assert!(b.contains("Never call `task_update`"));
    }

    #[test]
    fn a_helper_with_no_hq_connection_is_not_told_to_call_tools_it_does_not_have() {
        let b = brief("tk-1", "Fix the login page", "", false);
        assert!(b.contains("tk-1") && b.contains("withheld"));
        assert!(b.contains("not connected to you"));
        assert!(b.contains("Never print"));
        // It is named only to say it is absent, never as something to call.
        assert!(!b.contains("Call `sandbox_request`") && !b.contains("call `report_blocked`"));
        assert!(!b.contains("task_update"));
        assert!(brief("tk-1", "g", "", true).contains("call `report_blocked`"));
    }

    #[test]
    fn the_withheld_note_names_the_ways_to_pass_the_rest_on() {
        for resuming in [true, false] {
            let n = withheld_note(resuming);
            assert!(
                n.contains("task_update") && n.contains("harness_session_send"),
                "{n}"
            );
        }
        assert!(withheld_note(false).contains("only the stored text of its task"));
    }
}
