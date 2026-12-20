use super::*;

fn scope() -> Scope {
    Scope {
        hosts: vec!["laptop".into()],
        folders: vec!["/work/app".into()],
        repos: vec!["acme/app".into()],
        tasks: vec!["HQ-1".into(), "init-9".into()],
    }
}

fn charter() -> Charter {
    Charter::from_fields(Fields {
        goal: "Build the launcher home screen",
        done: vec!["tests pass".into()],
        scope: scope(),
        ..Fields::default()
    })
    .unwrap()
}

fn live() -> State {
    State::default()
}

fn t<'a>() -> Target<'a> {
    Target::default()
}

#[test]
fn a_charter_names_a_goal_and_what_it_reaches() {
    assert!(Charter::from_fields(Fields::default()).is_err());
    let no_scope = Charter::from_fields(Fields {
        goal: "do things",
        ..Fields::default()
    });
    assert!(no_scope.is_err(), "a charter with no scope is refused");
    let c = charter();
    assert_eq!(c.time_limit_secs(), 8 * 3600);
    assert_eq!(c.helpers_at_once(), 20);
    assert_eq!(c.no_progress_turns(), 3);
    assert_eq!(c.classes().len(), 10);
    assert_eq!(c.allowance().reserve_percent(), 15.0);
    assert_eq!(c.allowance().metered_soft_cents(), None);
}

#[test]
fn limits_and_paths_are_checked() {
    let with = |f: &dyn Fn(&mut Fields<'_>)| {
        let mut fields = Fields {
            goal: "g",
            scope: scope(),
            ..Fields::default()
        };
        f(&mut fields);
        Charter::from_fields(fields)
    };
    assert!(with(&|f| f.time_limit_secs = Some(10)).is_err());
    assert!(with(&|f| f.time_limit_secs = Some(MAX_HOURS * 3600 + 1)).is_err());
    assert!(with(&|f| f.time_limit_secs = Some(MAX_HOURS * 3600)).is_ok());
    assert!(with(&|f| f.helpers_at_once = Some(0)).is_err());
    assert!(with(&|f| f.helpers_at_once = Some(MAX_HELPERS + 1)).is_err());
    assert!(with(&|f| f.no_progress_turns = Some(0)).is_err());
    assert!(with(&|f| f.classes = Some(vec![])).is_err());
    for folder in ["relative/app", "/", "/work", "/work/../etc/app"] {
        assert!(
            with(&|f| f.scope.folders = vec![folder.into()]).is_err(),
            "{folder}"
        );
    }
    for repo in ["app", "a b/c", "../x/y", "acme/app/extra"] {
        assert!(
            with(&|f| f.scope.repos = vec![repo.into()]).is_err(),
            "{repo}"
        );
    }
    assert!(with(&|f| f.scope.hosts = vec!["$(id)".into()]).is_err());
}

#[test]
fn there_is_no_dollar_cap_and_the_soft_line_is_bounded() {
    assert!(Allowance::new(15.0, Pace::Warn, None).is_ok());
    assert!(Allowance::new(51.0, Pace::Warn, None).is_err());
    assert!(Allowance::new(-1.0, Pace::Warn, None).is_err());
    assert!(Allowance::new(f64::NAN, Pace::Warn, None).is_err());
    assert!(Allowance::new(15.0, Pace::Block, Some(0)).is_err());
    assert!(Allowance::new(15.0, Pace::Block, Some(MAX_METERED_SOFT_CENTS + 1)).is_err());
    assert!(Allowance::new(15.0, Pace::Block, Some(2_000)).is_ok());
}

// Every row of 6.1, covered inside the scope and not outside it.
#[test]
fn row_1_files_and_shell_inside_the_charter_folders() {
    let c = charter();
    let inside = |f| {
        Act::work(
            Class::WorktreeWork,
            Target {
                folder: Some(f),
                ..t()
            },
        )
    };
    assert!(c.covers(&inside("/work/app"), &live()).is_covered());
    assert!(c.covers(&inside("/work/app/src"), &live()).is_covered());
    for f in ["/work/other", "/work/app/../other", "/work/app-two"] {
        assert!(!c.covers(&inside(f), &live()).is_covered(), "{f}");
    }
    let nowhere = Act::work(Class::WorktreeWork, t());
    assert!(!c.covers(&nowhere, &live()).is_covered());
}

#[test]
fn row_2_publish_is_an_hq_branch_of_a_charter_repository_and_never_a_default_branch() {
    let c = charter();
    let push = |repo, branch| {
        Act::work(
            Class::Publish,
            Target {
                repo: Some(repo),
                branch: Some(branch),
                ..t()
            },
        )
    };
    assert!(
        c.covers(&push("acme/app", "hq/home-023"), &live())
            .is_covered()
    );
    assert!(
        c.covers(&push("ACME/App", "hq/home-023"), &live())
            .is_covered()
    );
    // Another repository asks as usual.
    assert!(matches!(
        c.covers(&push("acme/other", "hq/x"), &live()),
        Cover::Outside(_)
    ));
    // A branch that is not an hq/ branch asks as usual.
    assert!(matches!(
        c.covers(&push("acme/app", "feature/x"), &live()),
        Cover::Outside(_)
    ));
    assert!(matches!(
        c.covers(&push("acme/app", "hq/"), &live()),
        Cover::Outside(_)
    ));
    // The default and release branches are the floor's merge: the owner decides.
    for b in ["main", "master", "release/1"] {
        assert!(
            matches!(c.covers(&push("acme/app", b), &live()), Cover::Owner(_)),
            "{b}"
        );
    }
    // A pull request without a branch yet is covered by repository alone.
    let pr = Act::work(
        Class::Publish,
        Target {
            repo: Some("acme/app"),
            ..t()
        },
    );
    assert!(c.covers(&pr, &live()).is_covered());
}

#[test]
fn row_3_host_builds_need_the_computer_and_a_charter_folder() {
    let c = charter();
    let build = |host, folder| {
        Act::work(
            Class::HostBuild,
            Target {
                host,
                folder,
                ..t()
            },
        )
    };
    assert!(
        c.covers(&build(Some("laptop"), Some("/work/app")), &live())
            .is_covered()
    );
    assert!(
        c.covers(&build(None, Some("/work/app")), &live())
            .is_covered()
    );
    assert!(
        !c.covers(&build(Some("phone"), Some("/work/app")), &live())
            .is_covered()
    );
    assert!(
        !c.covers(&build(Some("laptop"), Some("/work/elsewhere")), &live())
            .is_covered()
    );
}

#[test]
fn row_4_grants_stay_inside_the_folders() {
    let c = charter();
    let grant = |f| Act::work(Class::Grants, Target { folder: f, ..t() });
    assert!(
        c.covers(&grant(Some("/work/app/target")), &live())
            .is_covered()
    );
    assert!(
        !c.covers(&grant(Some("/Users/me/.ssh")), &live())
            .is_covered()
    );
    assert!(!c.covers(&grant(None), &live()).is_covered());
}

#[test]
fn rows_5_and_6_hold_while_the_charter_is_live() {
    let c = charter();
    for class in [Class::DriverLimits, Class::FollowUp] {
        assert!(c.covers(&Act::work(class, t()), &live()).is_covered());
    }
}

#[test]
fn row_10_ci_and_lane_work_is_an_hq_branch_of_a_charter_repo_or_a_helper_of_the_chat() {
    let c = charter();
    let on = |repo, branch, host| {
        Act::work(
            Class::CiAndLane,
            Target {
                repo,
                branch,
                host,
                ..t()
            },
        )
    };
    let covered = |act: &Act<'_>| c.covers(act, &live()).is_covered();
    // A CI fix or a rebase of a pull request's own hq/ branch, on the charter's computer.
    assert!(covered(&on(
        Some("acme/app"),
        Some("hq/home-1"),
        Some("laptop")
    )));
    assert!(covered(&on(Some("ACME/app"), Some("hq/home-1"), None)));
    // Another repository, another computer, a branch that is not an hq/ one: asks.
    assert!(!covered(&on(Some("acme/other"), Some("hq/home-1"), None)));
    assert!(!covered(&on(
        Some("acme/app"),
        Some("hq/home-1"),
        Some("desktop")
    )));
    assert!(!covered(&on(Some("acme/app"), Some("feat/x"), None)));
    // A default branch is the floor's merge: the owner's, whatever the charter says.
    for branch in ["main", "master", "release/1"] {
        let verdict = c.covers(&on(Some("acme/app"), Some(branch), None), &live());
        assert!(matches!(verdict, Cover::Owner(_)), "{branch}: {verdict:?}");
    }
    // A lane move names no repository: only a helper the chat started.
    let lane = |own_helper| Act::work(Class::CiAndLane, Target { own_helper, ..t() });
    assert!(covered(&lane(true)));
    assert!(!covered(&lane(false)));
    // The owner left the row out: it asks.
    let no_ci = Charter::from_fields(Fields {
        goal: "g",
        scope: scope(),
        classes: Some(vec![Class::Publish]),
        ..Fields::default()
    })
    .unwrap();
    assert!(
        !no_ci
            .covers(&on(Some("acme/app"), Some("hq/home-1"), None), &live())
            .is_covered()
    );
}

#[test]
fn row_7_tasks_are_the_charters_and_watches_end_with_it() {
    let c = charter();
    let task = |id| {
        Act::work(
            Class::TasksAndWatches,
            Target {
                task: Some(id),
                ..t()
            },
        )
    };
    assert!(c.covers(&task("HQ-1"), &live()).is_covered());
    assert!(!c.covers(&task("HQ-77"), &live()).is_covered());
    let watch = |until| {
        Act::work(
            Class::TasksAndWatches,
            Target {
                until_secs: until,
                ..t()
            },
        )
    };
    assert!(c.covers(&watch(Some(3600)), &live()).is_covered());
    assert!(!c.covers(&watch(None), &live()).is_covered());
    assert!(!c.covers(&watch(Some(9 * 3600)), &live()).is_covered());
    // Later in the charter's life the same watch no longer fits.
    let late = State {
        age_secs: 7 * 3600 + 1800,
        ..live()
    };
    assert!(!c.covers(&watch(Some(3600)), &late).is_covered());
}

#[test]
fn row_8_messages_go_only_to_helpers_the_charter_started() {
    let c = charter();
    let msg = |own| {
        Act::work(
            Class::HelperMessages,
            Target {
                own_helper: own,
                ..t()
            },
        )
    };
    assert!(c.covers(&msg(true), &live()).is_covered());
    assert!(!c.covers(&msg(false), &live()).is_covered());
}

#[test]
fn row_9_the_next_task_is_one_of_the_charters_initiative() {
    let c = charter();
    let next = |id| Act::work(Class::NextTask, Target { task: id, ..t() });
    assert!(c.covers(&next(Some("init-9")), &live()).is_covered());
    assert!(!c.covers(&next(Some("init-2")), &live()).is_covered());
    assert!(!c.covers(&next(None), &live()).is_covered());
}

// Every row of 6.2 always asks, with every class on and any target.
#[test]
fn every_floor_row_asks_whatever_the_charter_says() {
    let all_on = charter();
    for f in Floor::ALL {
        let verdict = all_on.covers(&Act::Floor(f), &live());
        assert!(matches!(verdict, Cover::Owner(_)), "{f:?}: {verdict:?}");
        assert!(!f.why().is_empty());
        assert_eq!(verdict.verdict(), "owner");
    }
    // Not even a charter that has ended, or one whose clock ran out, turns a floor into covered.
    let over = State {
        ended: true,
        ..live()
    };
    for f in Floor::ALL {
        assert!(matches!(
            all_on.covers(&Act::Floor(f), &over),
            Cover::Owner(_)
        ));
    }
}

#[test]
fn a_class_the_owner_left_out_stays_an_ask() {
    let c = Charter::from_fields(Fields {
        goal: "g",
        scope: scope(),
        classes: Some(vec![Class::WorktreeWork]),
        ..Fields::default()
    })
    .unwrap();
    let push = Act::work(
        Class::Publish,
        Target {
            repo: Some("acme/app"),
            branch: Some("hq/x"),
            ..t()
        },
    );
    assert!(matches!(c.covers(&push, &live()), Cover::Outside(_)));
    let edit = Act::work(
        Class::WorktreeWork,
        Target {
            folder: Some("/work/app"),
            ..t()
        },
    );
    assert!(c.covers(&edit, &live()).is_covered());
}

#[test]
fn a_charter_ends_on_time_on_no_progress_and_on_stop() {
    let c = charter();
    assert_eq!(c.end_reason(&live()), None);
    let late = State {
        age_secs: 8 * 3600,
        ..live()
    };
    assert_eq!(c.end_reason(&late), Some(EndWhy::TimeUp));
    let stuck = State {
        no_progress: 3,
        ..live()
    };
    assert_eq!(c.end_reason(&stuck), Some(EndWhy::NoProgress));
    let stopped = State {
        ended: true,
        ..live()
    };
    assert_eq!(c.end_reason(&stopped), Some(EndWhy::Stopped));
    // An over charter covers nothing, from the first second.
    let edit = Act::work(
        Class::WorktreeWork,
        Target {
            folder: Some("/work/app"),
            ..t()
        },
    );
    for s in [late, stuck, stopped] {
        assert!(matches!(c.covers(&edit, &s), Cover::Outside(_)));
    }
}

#[test]
fn progress_resets_on_any_change_and_counts_unchanged_turns() {
    assert_eq!(next_no_progress(0, None, "a"), 0);
    assert_eq!(next_no_progress(0, Some("a"), "a"), 1);
    assert_eq!(next_no_progress(1, Some("a"), "a"), 2);
    assert_eq!(next_no_progress(2, Some("a"), "b"), 0);
}

#[test]
fn class_names_round_trip() {
    for c in Class::ALL {
        assert_eq!(Class::parse(c.as_str()), Some(c));
        assert!(!c.words().is_empty());
    }
    assert_eq!(Class::parse("merge"), None);
    assert!(is_charter_branch("hq/home-023"));
    assert!(!is_charter_branch("main"));
    assert!(!is_charter_branch("hq/"));
}

#[test]
fn the_tools_that_are_the_floor_by_name_are_listed() {
    for tool in [
        "pr_merge",
        "model_switch",
        "config_edit",
        "host_update",
        "host_add",
        "remote_mcp_add",
        "helper_setup",
        "browser",
        "phone_adb",
        "google_workspace",
        "charter",
        "job_card",
    ] {
        assert!(floor_of_tool(tool).is_some(), "{tool}");
    }
    assert_eq!(floor_of_tool("pr_merge"), Some(Floor::Merge));
    for tool in ["git_pr", "git_commit", "bash", "host_run", "write_file"] {
        assert_eq!(floor_of_tool(tool), None, "{tool}");
    }
}

fn walk_away() -> Charter {
    Charter::from_fields(Fields {
        goal: "Walking away",
        scope: Scope {
            repos: vec!["acme/app".into()],
            ..Scope::default()
        },
        time_limit_secs: Some(3 * 3600),
        walk_away: true,
        ..Fields::default()
    })
    .unwrap()
}

#[test]
fn walk_away_needs_no_list_of_folders_and_is_never_longer_than_a_day() {
    let c = walk_away();
    assert!(c.is_walk_away());
    assert_eq!(c.classes().len(), 11);
    assert_eq!(c.helpers_at_once(), 20);
    let long = |h: i64| {
        Charter::from_fields(Fields {
            goal: "g",
            time_limit_secs: Some(h * 3600),
            walk_away: true,
            ..Fields::default()
        })
    };
    assert!(long(24).is_ok());
    assert!(long(25).is_err(), "never open-ended");
    // An ordinary charter keeps its own limits and never gets the eleventh class by default.
    assert_eq!(charter().classes().len(), 10);
    assert!(!charter().includes(Class::OwnSettings));
}

#[test]
fn walk_away_reaches_any_task_any_work_folder_and_any_feature_branch_but_not_a_default_one() {
    let c = walk_away();
    let task = Target {
        task: Some("anything-at-all"),
        ..t()
    };
    assert_eq!(
        c.covers(&Act::work(Class::NextTask, task), &live()),
        Cover::Covered
    );
    let build = |folder| Target {
        folder: Some(folder),
        ..t()
    };
    assert_eq!(
        c.covers(
            &Act::work(Class::HostBuild, build("/Users/alice/Documents/GitHub/app")),
            &live()
        ),
        Cover::Covered
    );
    assert!(matches!(
        c.covers(
            &Act::work(Class::HostBuild, build("/tmp/downloaded")),
            &live()
        ),
        Cover::Outside(_)
    ));
    let push = |branch| Target {
        repo: Some("acme/app"),
        branch: Some(branch),
        ..t()
    };
    assert_eq!(
        c.covers(&Act::work(Class::Publish, push("feature/x")), &live()),
        Cover::Covered
    );
    for protected in ["main", "master", "release/1.0"] {
        assert!(
            matches!(
                c.covers(&Act::work(Class::Publish, push(protected)), &live()),
                Cover::Owner(_)
            ),
            "{protected}"
        );
    }
    // A repository it was not given asks.
    let other = Target {
        repo: Some("evil/app"),
        branch: Some("feature/x"),
        ..t()
    };
    assert!(matches!(
        c.covers(&Act::work(Class::Publish, other), &live()),
        Cover::Outside(_)
    ));
}

#[test]
fn only_walk_away_covers_the_owners_reversible_settings_and_the_floor_is_unmoved() {
    assert_eq!(
        walk_away().covers(&Act::work(Class::OwnSettings, t()), &live()),
        Cover::Covered
    );
    let ordinary = Charter::from_fields(Fields {
        goal: "g",
        scope: scope(),
        classes: Some(Class::ALL.to_vec()),
        ..Fields::default()
    })
    .unwrap();
    assert!(matches!(
        ordinary.covers(&Act::work(Class::OwnSettings, t()), &live()),
        Cover::Outside(_)
    ));
    for floor in Floor::ALL {
        assert!(
            matches!(
                walk_away().covers(&Act::Floor(floor), &live()),
                Cover::Owner(_)
            ),
            "{floor:?}"
        );
    }
}

#[test]
fn walk_away_does_not_end_for_a_quiet_spell_only_at_its_time_or_on_stop() {
    let c = walk_away();
    let quiet = State {
        no_progress: 50,
        ..live()
    };
    assert_eq!(c.end_reason(&quiet), None);
    let late = State {
        age_secs: 3 * 3600,
        ..live()
    };
    assert_eq!(c.end_reason(&late), Some(EndWhy::TimeUp));
    let stopped = State {
        ended: true,
        ..live()
    };
    assert_eq!(c.end_reason(&stopped), Some(EndWhy::Stopped));
}
