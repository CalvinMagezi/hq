//! Which folders count as the owner's work folders, where a build, a test or a git command runs
//! with no card.
//!
//! A command in a project runs that project's own code (build scripts, tests, git hooks) with the
//! owner's logins, so "no card" is only safe where the code is the owner's own. HQ cannot read
//! the computer's disk from here, so the test is the folder's name: it sits inside one of the
//! usual places people keep their projects, or inside a root the owner listed
//! (`agent_host.host_run_work_roots`). A repository downloaded to `Downloads`, `/tmp` or the
//! desktop is none of those and still asks. The folder itself (`~/Developer`) is not a project.

/// Usual places for projects, under a home folder (`/Users/<name>` or `/home/<name>`).
const USUAL_ROOTS: &[&str] = &[
    "Documents/GitHub",
    "Documents/Projects",
    "Documents/Code",
    // Where HQ makes a helper's own worktree (`<HQ folder>/worktrees/<repository>/<session>`).
    "Documents/HQ/worktrees",
    "GitHub",
    "Developer",
    "Projects",
    "projects",
    "code",
    "Code",
    "src",
    "dev",
    "repos",
    "workspace",
    "git",
];

fn parts(path: &str) -> Vec<&str> {
    path.split('/').filter(|c| !c.is_empty()).collect()
}

/// The folders after the home folder, when `cwd` is under `/Users/<name>` or `/home/<name>`.
fn under_home(cwd: &[&str]) -> Option<usize> {
    matches!(cwd.first(), Some(&"Users" | &"home")).then_some(2)
}

/// Whether `cwd` is strictly inside the root `root` (an absolute path, or `~/...` for any home).
fn inside_root(cwd: &[&str], root: &str) -> bool {
    let root = root.trim();
    if let Some(rel) = root.strip_prefix("~/") {
        let rel = parts(rel);
        return !rel.is_empty()
            && under_home(cwd)
                .is_some_and(|h| cwd.len() > h + rel.len() && cwd[h..h + rel.len()] == rel[..]);
    }
    let abs = parts(root);
    root.starts_with('/') && abs.len() >= 2 && cwd.len() > abs.len() && cwd[..abs.len()] == abs[..]
}

/// The usual project roots that exist under `home`, and the absolute roots of `extra` that exist.
/// Walk-away mode confines a shell command to these (`hq_agent::governance::charter_cover`).
pub fn usual_roots(home: &std::path::Path, extra: &[String]) -> Vec<std::path::PathBuf> {
    USUAL_ROOTS
        .iter()
        .map(|r| home.join(r))
        .chain(
            extra
                .iter()
                .filter(|r| r.starts_with('/'))
                .map(std::path::PathBuf::from),
        )
        .filter(|p| p.is_dir())
        .collect()
}

/// Whether `cwd` is inside a work folder: one of the usual places, or one of `extra`.
pub fn is_work_folder(cwd: &str, extra: &[String]) -> bool {
    let c = parts(cwd);
    USUAL_ROOTS
        .iter()
        .any(|r| inside_root(&c, &format!("~/{r}")))
        || extra.iter().any(|r| inside_root(&c, r))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_in_the_usual_places_are_work_folders() {
        for cwd in [
            "/Users/alice/Documents/GitHub/hq",
            "/Users/alice/Documents/GitHub/hq/crates/hq-tools",
            "/Users/alice/Developer/app",
            "/home/alice/src/tool",
        ] {
            assert!(is_work_folder(cwd, &[]), "{cwd}");
        }
    }

    #[test]
    fn downloads_the_root_itself_and_system_places_are_not() {
        for cwd in [
            "/Users/alice/Downloads/some-repo",
            "/Users/alice/Desktop/some-repo",
            "/Users/alice/Documents/HQ",
            "/Users/alice/Documents/GitHub",
            "/Users/alice/Developer",
            "/tmp/build",
            "/private/tmp/build",
            "/opt/src/thing",
            "/Users/alice",
        ] {
            assert!(!is_work_folder(cwd, &[]), "{cwd}");
        }
    }

    #[test]
    fn a_listed_root_adds_its_projects_only() {
        let extra = vec!["~/Work".to_string(), "/srv/builds".to_string()];
        assert!(is_work_folder("/Users/alice/Work/app", &extra));
        assert!(is_work_folder("/srv/builds/app", &extra));
        assert!(!is_work_folder("/Users/alice/Work", &extra));
        assert!(!is_work_folder("/srv/builds", &extra));
        assert!(!is_work_folder("/srv/other/app", &extra));
        // A root too short to mean a project (`/`, `/Users`) lists nothing.
        let wide = vec!["/".to_string(), "/Users".to_string(), "~/".to_string()];
        assert!(!is_work_folder("/Users/alice/Downloads/x", &wide));
    }
}
