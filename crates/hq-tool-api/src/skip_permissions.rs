//! Whether the call that is running now was let through by the owner's Skip permissions switch
//! (`docs/security/SKIP_PERMISSIONS.md`).
//!
//! The approval layer (`hq-agent::governance`) sets it around each call it judged, and nothing else
//! does: no argument carries it, so no model, helper or connector can claim it. It says "this call",
//! not "the switch is on": work HQ starts by itself keeps the usual rules while the switch is on.
//!
//! Read it once, at the start of `execute`: it does not follow into a spawned task or a blocking
//! thread.

use std::future::Future;

tokio::task_local! {
    static SKIPPING: bool;
}

/// Runs `work` as a call the switch let through (`true`), or as any other call (`false`). A call
/// made inside another one gets its own answer, never the outer one's.
pub async fn scoped<F: Future>(skipping: bool, work: F) -> F::Output {
    SKIPPING.scope(skipping, work).await
}

/// Whether the running call was let through by the switch.
pub fn on() -> bool {
    SKIPPING.try_with(|s| *s).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_the_call_itself_is_let_through() {
        assert!(!on());
        scoped(true, async {
            assert!(on());
            scoped(false, async { assert!(!on()) }).await;
            assert!(on());
            assert!(!tokio::spawn(async { on() }).await.unwrap());
        })
        .await;
        assert!(!on());
    }
}
