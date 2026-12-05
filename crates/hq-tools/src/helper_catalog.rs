//! The helpers HQ can set up for the owner, and exactly how. Every command here is fixed in this
//! file: a model, a chat or a web request names a helper by id and never supplies a command. The
//! install lines are the vendors' own documented installers; they download and run vendor code on
//! the owner's computer, which is why setting up needs the owner's one approval (`docs/HELPER_SETUP.md`).

/// One way to install a helper. The first whose `needs` are all on the computer is used.
#[derive(Debug)]
pub struct Install {
    /// Programs this recipe runs.
    pub needs: &'static [&'static str],
    /// Run by `bash -c`, from a fixed string.
    pub script: &'static str,
    /// What the owner is told it does.
    pub label: &'static str,
}

/// How a helper's sign-in is asked about.
#[derive(Debug)]
pub struct Status {
    /// Exit status zero and no "not signed in" wording means signed in.
    pub argv: &'static [&'static str],
}

#[derive(Debug)]
pub struct Helper {
    /// The harness name HQ starts sessions with (`harness_session_spawn`).
    pub id: &'static str,
    pub title: &'static str,
    /// One line in the owner's words: what it is for.
    pub blurb: &'static str,
    /// What is known about starting free. Never a promise: the vendor sets and changes the limits.
    pub free_note: &'static str,
    /// Program names to look for, the first being the one HQ starts.
    pub programs: &'static [&'static str],
    pub installs: &'static [Install],
    /// Starts the sign-in on the computer: it opens the vendor's page in the browser there, or
    /// prints a link when there is none. Exit status zero means the sign-in worked. Empty when the
    /// helper signs in only inside its own screen (`sign_in_by_hand`): HQ says so and runs nothing.
    pub login: &'static [&'static str],
    pub status: Option<Status>,
}

pub const CATALOG: &[Helper] = &[
    Helper {
        id: "claude-code",
        title: "Claude Code",
        blurb: "Coding helper from Anthropic. Signs in with a Claude account.",
        free_note: "It needs a paid Claude plan or a Console account. Anthropic sets the plans and can change them.",
        programs: &["claude"],
        installs: &[
            Install {
                needs: &["curl", "bash"],
                script: "curl -fsSL https://claude.ai/install.sh | bash",
                label: "Anthropic's own installer (claude.ai/install.sh)",
            },
            Install {
                needs: &["brew"],
                script: "brew install --cask claude-code",
                label: "Homebrew (brew install --cask claude-code)",
            },
        ],
        // Its sign-in is a screen inside the program, not a command.
        login: &[],
        status: None,
    },
    Helper {
        id: "github-copilot",
        title: "GitHub Copilot",
        blurb: "Coding helper from GitHub. Signs in with a GitHub account that has Copilot.",
        free_note: "A GitHub account with a Copilot plan. GitHub sets what a free plan includes and can change it.",
        programs: &["copilot"],
        installs: &[
            Install {
                needs: &["curl", "bash"],
                script: "curl -fsSL https://gh.io/copilot-install | bash",
                label: "GitHub's own installer (gh.io/copilot-install)",
            },
            Install {
                needs: &["npm"],
                script: "npm install -g --prefix \"$HOME/.local\" @github/copilot",
                label: "npm, into your home folder (@github/copilot)",
            },
        ],
        // Its sign-in is the /login command inside the program.
        login: &[],
        status: None,
    },
    Helper {
        id: "cursor",
        title: "Cursor",
        blurb: "Coding helper from Cursor. Good for building and fixing a project end to end.",
        free_note: "You can sign in with a free Cursor account to try it. Cursor sets the limits and can change them.",
        programs: &["cursor-agent", "agent"],
        installs: &[Install {
            needs: &["curl", "bash"],
            script: "curl https://cursor.com/install -fsS | bash",
            label: "Cursor's own installer (cursor.com/install)",
        }],
        login: &["cursor-agent", "login"],
        status: Some(Status {
            argv: &["cursor-agent", "status"],
        }),
    },
    Helper {
        id: "codex",
        title: "Codex",
        blurb: "Coding helper from OpenAI. Signs in with a ChatGPT account.",
        free_note: "It works with a ChatGPT account. What a free account includes is up to OpenAI and changes.",
        programs: &["codex"],
        installs: &[
            Install {
                needs: &["brew"],
                script: "brew install --cask codex",
                label: "Homebrew (brew install --cask codex)",
            },
            Install {
                needs: &["npm"],
                script: "npm install -g --prefix \"$HOME/.local\" @openai/codex",
                label: "npm, into your home folder (@openai/codex)",
            },
        ],
        login: &["codex", "login"],
        status: Some(Status {
            argv: &["codex", "login", "status"],
        }),
    },
    Helper {
        id: "antigravity",
        title: "Antigravity",
        blurb: "Coding helper from Google. Signs in with a Google account.",
        free_note: "You can sign in with a free Google account. Google sets the limits and can change them.",
        programs: &["agy"],
        installs: &[Install {
            needs: &["curl", "bash"],
            script: "curl -fsSL https://antigravity.google/cli/install.sh | bash",
            label: "Google's own installer (antigravity.google/cli)",
        }],
        // It has no sign-in command: it asks the first time something needs the model.
        login: &["agy", "-p", "say hi"],
        status: None,
    },
];

/// Whether the helper signs in only inside its own screen, so HQ can tell the owner where but not
/// do it.
pub fn sign_in_by_hand(helper: &Helper) -> bool {
    helper.login.is_empty()
}

pub fn find(id: &str) -> Option<&'static Helper> {
    CATALOG.iter().find(|h| h.id == id)
}

/// Every program name the catalog looks for.
pub fn all_programs() -> Vec<&'static str> {
    let mut names: Vec<&str> = CATALOG
        .iter()
        .flat_map(|h| {
            h.programs
                .iter()
                .chain(h.installs.iter().flat_map(|i| i.needs))
        })
        .copied()
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recipes_are_fixed_strings_with_no_placeholders() {
        for h in CATALOG {
            for i in h.installs {
                assert!(
                    !i.script.contains("{}") && !i.script.contains("{{"),
                    "{}",
                    h.id
                );
                assert!(!i.needs.is_empty(), "{}", h.id);
            }
            assert!(!h.free_note.to_lowercase().contains("guarantee"));
        }
    }
}
