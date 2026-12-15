use super::*;
use crate::grants::{AskReason, SandboxDelta};

fn card() -> JobCard {
    JobCard::from_fields(
        "/work/app",
        "laptop",
        "acme/app",
        "hq/build-app",
        None,
        Some(2),
    )
    .unwrap()
}

fn fresh() -> Scope {
    Scope::default()
}

fn grant(cap: Capability, res: &str) -> GrantRequest {
    GrantRequest {
        capability: cap,
        resource: res.into(),
    }
}

#[test]
fn the_floor_is_the_owners_with_or_without_a_card_and_a_card_cannot_lower_it() {
    let c = card().with_spend_cap_cents(Some(10_000)).unwrap();
    for a in [
        Action::Merge,
        Action::RaiseSpend,
        Action::SendExternal,
        Action::DeleteOutsideWorktree,
        Action::EditHqSecurity,
    ] {
        assert!(owner_floor(&a).is_some(), "{a:?}");
        assert!(matches!(c.covers(&a, &fresh()), Cover::Owner(_)), "{a:?}");
    }
}

#[test]
fn what_stays_inside_a_worktree_is_always_autonomous_even_when_the_card_is_over() {
    let c = card();
    let over = Scope {
        age_secs: c.time_limit_secs() + 1,
        helpers_started: 99,
        spent_cents: 1 << 40,
    };
    for l in [
        Local::WorktreeWork,
        Local::HelperControl,
        Local::VaultOrTask,
    ] {
        assert!(c.covers(&Action::Local(l), &over).is_covered());
        assert!(owner_floor(&Action::Local(l)).is_none());
    }
}

#[test]
fn a_spawn_is_covered_in_the_cards_folder_on_its_computer_under_the_cap() {
    let c = card();
    let spawn = |host, cwd| c.covers(&Action::SpawnHelper { host, cwd }, &fresh());
    assert!(spawn("", "/work/app").is_covered());
    assert!(spawn("laptop", "/work/app/src").is_covered());
    assert!(matches!(spawn("desktop", "/work/app"), Cover::Outside(_)));
    assert!(matches!(spawn("laptop", "/work/other"), Cover::Outside(_)));
    assert!(matches!(
        spawn("laptop", "/work/app/../x"),
        Cover::Outside(_)
    ));
    let full = Scope {
        helpers_started: 2,
        ..fresh()
    };
    let a = Action::SpawnHelper {
        host: "",
        cwd: "/work/app",
    };
    assert!(
        c.covers(
            &a,
            &Scope {
                helpers_started: 1,
                ..fresh()
            }
        )
        .is_covered()
    );
    assert!(matches!(c.covers(&a, &full), Cover::Outside(_)));
}

#[test]
fn time_and_dollars_end_what_a_card_covers() {
    let c = card().with_spend_cap_cents(Some(500)).unwrap();
    let a = Action::SpawnHelper {
        host: "",
        cwd: "/work/app",
    };
    let push = Action::PushBranch {
        repo: "acme/app",
        branch: "hq/build-app",
    };
    assert!(
        c.covers(
            &push,
            &Scope {
                spent_cents: 499,
                ..fresh()
            }
        )
        .is_covered()
    );
    for s in [
        Scope {
            spent_cents: 500,
            ..fresh()
        },
        Scope {
            age_secs: c.time_limit_secs(),
            ..fresh()
        },
    ] {
        assert!(matches!(c.covers(&a, &s), Cover::Outside(_)));
        assert!(matches!(c.covers(&push, &s), Cover::Outside(_)));
    }
    // No dollar cap: spend alone ends nothing.
    assert!(
        card()
            .covers(
                &a,
                &Scope {
                    spent_cents: 1 << 40,
                    ..fresh()
                }
            )
            .is_covered()
    );
}

#[test]
fn a_push_and_a_pull_request_are_covered_for_the_one_repository_and_branch_only() {
    let c = card();
    let push = |repo, branch| c.covers(&Action::PushBranch { repo, branch }, &fresh());
    assert!(push("acme/app", "hq/build-app").is_covered());
    for (repo, branch) in [
        ("acme/other", "hq/build-app"),
        ("acme/app", "hq/other"),
        ("acme/app", "main"),
        ("acme/app", "release/1"),
    ] {
        assert!(
            matches!(push(repo, branch), Cover::Outside(_)),
            "{repo} {branch}"
        );
    }
    assert!(
        c.covers(&Action::OpenPr { repo: "Acme/App" }, &fresh())
            .is_covered()
    );
    assert!(matches!(
        c.covers(&Action::OpenPr { repo: "acme/other" }, &fresh()),
        Cover::Outside(_)
    ));
}

#[test]
fn a_grant_follows_the_classifier_and_never_widens_it() {
    let c = card();
    let r = grant(Capability::FsWrite, "/work/app/target");
    let cases = [
        (Decision::Approve(SandboxDelta::default()), "covered"),
        (Decision::Ask(AskReason::OutsideProfile), "outside"),
        (Decision::Ask(AskReason::NoProfile), "outside"),
        (Decision::Refuse(RefuseReason::Invalid), "outside"),
        (Decision::Refuse(RefuseReason::Credentials), "halt"),
        (Decision::Refuse(RefuseReason::HomeRoot), "halt"),
    ];
    for (d, want) in cases {
        let got = c.covers(
            &Action::SandboxGrant {
                request: &r,
                decision: &d,
            },
            &fresh(),
        );
        assert_eq!(got.verdict(), want, "{d:?}");
    }
}

#[test]
fn a_secret_or_a_raw_address_halts_the_helper_whatever_the_classifier_said() {
    let c = card();
    let ok = Decision::Approve(SandboxDelta::default());
    for res in [
        "203.0.113.9",
        "203.0.113.9:8080",
        "[2001:db8::1]:443",
        "::1",
    ] {
        let r = grant(Capability::Egress, res);
        let got = c.covers(
            &Action::SandboxGrant {
                request: &r,
                decision: &ok,
            },
            &fresh(),
        );
        assert!(matches!(got, Cover::Halt(_)), "{res}");
    }
    let named = grant(Capability::Egress, "registry.npmjs.org:443");
    assert!(
        c.covers(
            &Action::SandboxGrant {
                request: &named,
                decision: &ok
            },
            &fresh()
        )
        .is_covered()
    );
    assert!(matches!(
        c.covers(
            &Action::ReadSecret {
                path: "/home/u/.aws/credentials"
            },
            &fresh()
        ),
        Cover::Halt(_)
    ));
    // Even a card that is over time halts a secret read: the pause is not a question of the clock.
    let over = Scope {
        age_secs: 1 << 40,
        ..fresh()
    };
    assert!(matches!(
        c.covers(&Action::ReadSecret { path: ".env" }, &over),
        Cover::Halt(_)
    ));
}

#[test]
fn secret_paths_are_recognised_loosely_and_plain_paths_are_not() {
    for p in [
        "/home/u/.ssh/id_rsa",
        "/home/u/.aws/config",
        "/work/app/.env",
        "/work/app/.env.production",
        "/work/app/certs/server.pem",
        "/work/app/api.key",
        "/work/app/client_secret.json",
        "/home/u/Library/Keychains/login.keychain-db",
        "/home/u/.npmrc",
    ] {
        assert!(secret_path(p), "{p}");
    }
    for p in [
        "/work/app/src/main.rs",
        "/work/app/.envrc.example.md",
        "/home/u/.cargo/registry",
        "/home/u/.gradle/caches",
        "/tmp/build",
        "",
    ] {
        assert!(!secret_path(p), "{p}");
    }
}

#[test]
fn the_log_names_targets_but_never_a_secret() {
    let r = grant(Capability::FsRead, "/home/u/.ssh/id_rsa");
    let d = Decision::Refuse(RefuseReason::Credentials);
    let a = Action::SandboxGrant {
        request: &r,
        decision: &d,
    };
    assert_eq!(a.subject(), "fs_read: (withheld)");
    assert!(
        !Action::ReadSecret {
            path: "/home/u/.ssh/id_rsa"
        }
        .subject()
        .contains("ssh")
    );
    let ip = grant(Capability::Egress, "203.0.113.9");
    let ok = Decision::Approve(SandboxDelta::default());
    assert!(
        !Action::SandboxGrant {
            request: &ip,
            decision: &ok
        }
        .subject()
        .contains("203")
    );
    assert_eq!(
        Action::PushBranch {
            repo: "acme/app",
            branch: "hq/x"
        }
        .subject(),
        "acme/app@hq/x"
    );
}

#[test]
fn the_dollar_cap_and_the_time_are_bounded_when_the_card_is_made() {
    assert_eq!(crate::job_card::DEFAULT_TIME_SECS, 8 * 3600);
    assert_eq!(crate::job_card::MAX_TIME_SECS, 72 * 3600);
    let c = card();
    assert!(c.clone().with_spend_cap_cents(Some(0)).is_err());
    assert!(c.clone().with_spend_cap_cents(Some(-5)).is_err());
    assert!(
        c.clone()
            .with_spend_cap_cents(Some(crate::job_card::MAX_SPEND_CAP_CENTS + 1))
            .is_err()
    );
    assert_eq!(
        c.with_spend_cap_cents(Some(2_500))
            .unwrap()
            .spend_cap_cents(),
        Some(2_500)
    );
    assert_eq!(card().spend_cap_cents(), None);
}
