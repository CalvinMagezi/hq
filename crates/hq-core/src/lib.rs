//! Core types and configuration for Agent-HQ.

pub mod approval_key;
pub mod approval_load;
pub mod ask;
pub mod brief_words;
pub mod briefs;
pub mod build_info;
pub mod capability;
pub mod cargo_test;
pub mod charter;
pub mod command_policy;
pub mod command_words;
pub mod config;
pub mod contributor;
pub mod credential_finder;
pub mod critic;
pub mod daemon_restart;
pub mod discord_access;
pub mod disk;
pub mod disk_reserve;
pub mod envelope;
pub mod frames;
pub mod frontmatter_utils;
pub mod fs_atomic;
pub mod fs_lock;
pub mod fs_private;
pub mod goal;
pub mod grants;
pub mod handoff;
pub mod hardware;
pub mod harness_alias;
pub mod heartbeat;
pub mod identity;
pub mod intake;
pub mod job_card;
pub mod losing;
pub mod machine;
pub mod machine_clean;
pub mod machine_facts;
pub mod machine_ops;
pub mod mailbox;
pub mod merge_check;
pub mod merge_on_green;
pub mod microcompact;
pub mod middleware;
pub mod model_server;
pub mod night;
pub mod open_files;
pub mod pairing;
pub mod paths;
pub mod presence;
pub mod privacy;
pub mod private_details;
pub mod private_words;
pub mod prose_quality;
pub mod public_ip;
pub mod publish_check;
pub mod pulse;
pub mod quick_replies;
pub mod quota;
pub mod redact;
pub mod refusal;
pub mod restore_point;
pub mod rule_words;
pub mod self_management;
pub mod sensitive;
pub mod server_proof;
pub mod settings_cards;
pub mod setup_provider;
pub mod sign_in_prompt;
pub mod step_words;
pub mod telegram_access;
#[cfg(any(test, feature = "test-util"))]
pub mod test_util;
pub mod text;
pub mod tokens;
pub mod tool_bundle;
pub mod types;
pub mod unblock;
pub mod walk_away;
pub mod watch;
pub mod work_folder;

pub use config::HqConfig;
pub use identity::{RequestIdentity, RequestSource};

/// Resolve the vault's skills directory.
///
/// Three spellings accumulated across the codebase — `skills`, `Skills`, and
/// `_skills` — which macOS's case-insensitive filesystem hid. On Linux (this
/// repo ships a Dockerfile) they are three different directories, so a skill
/// written through one path is invisible through another. `skills` is
/// canonical; the others resolve only when they already exist on disk.
pub fn skills_dir(vault_path: &std::path::Path) -> std::path::PathBuf {
    let canonical = vault_path.join("skills");
    if canonical.is_dir() {
        return canonical;
    }
    for legacy in ["Skills", "_skills"] {
        let candidate = vault_path.join(legacy);
        if candidate.is_dir() {
            tracing::warn!(
                path = %candidate.display(),
                "using legacy skills directory; rename it to `skills`"
            );
            return candidate;
        }
    }
    canonical
}

#[cfg(test)]
mod skills_dir_tests {
    use super::skills_dir;

    #[test]
    fn defaults_to_lowercase_when_nothing_exists() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(skills_dir(tmp.path()), tmp.path().join("skills"));
    }

    #[test]
    fn prefers_the_canonical_directory_when_it_exists() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("skills")).unwrap();
        assert_eq!(skills_dir(tmp.path()), tmp.path().join("skills"));
    }

    /// Only meaningful on a case-sensitive filesystem. On macOS `skills` and
    /// `Skills` are the same inode, so the canonical branch matches first and
    /// there is nothing to fall back to — which is the correct answer there.
    #[test]
    fn falls_back_to_a_legacy_directory_when_canonical_is_absent() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("_skills")).unwrap();
        let resolved = skills_dir(tmp.path());
        assert_eq!(resolved, tmp.path().join("_skills"));
    }
}
