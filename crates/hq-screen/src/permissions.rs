//! The two permissions a Mac has to give the host, and how to say which are missing. One sentence
//! for every place that refuses, so nobody is sent to turn on one, told of the other next time, or
//! told to turn on what already shows as on.

/// The permissions in `missing`, by the names System Settings uses, joined for a sentence.
pub fn permission_names(missing: &[&str]) -> Option<String> {
    let names: Vec<&str> = [
        ("screen_recording", "Screen Recording"),
        ("accessibility", "Accessibility"),
    ]
    .into_iter()
    .filter(|(key, _)| missing.contains(key))
    .map(|(_, name)| name)
    .collect();
    (!names.is_empty()).then(|| names.join(" and "))
}

/// What to do on the Mac about every permission in `missing`, or `None` when none of them is one.
/// `program` is the `hq` the host runs, which is the one macOS has to hold.
pub fn permission_fix(missing: &[&str], program: Option<&str>) -> Option<String> {
    let names = permission_names(missing)?;
    let program = program.unwrap_or("hq");
    Some(format!(
        "On that Mac, in System Settings, Privacy and Security, turn on hq under {names}, then run \
         `hq host reload` there (its terminals keep running). If hq already shows as on, macOS is \
         holding it for an older copy of hq: remove it with −, add {program} with +, and reload. \
         `hq doctor` on that Mac checks for this."
    ))
}

/// The error for a call a missing permission stops: all of them, not only the one it ran into.
pub(crate) fn refused(missing: &[&str], what: &str) -> String {
    let fix = permission_fix(missing, this_program().as_deref()).unwrap_or_default();
    format!("HQ is not allowed to {what} this screen yet. {fix}")
}

/// This program's path, with the home folder written as `~`.
pub(crate) fn this_program() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let home = std::env::var_os("HOME");
    Some(
        match home.and_then(|home| exe.strip_prefix(home).ok().map(|p| p.to_path_buf())) {
            Some(rest) => format!("~/{}", rest.display()),
            None => exe.display().to_string(),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_missing_permission_is_named_at_once() {
        let both = ["accessibility", "screen_recording"];
        assert_eq!(
            permission_names(&both).unwrap(),
            "Screen Recording and Accessibility"
        );
        let fix = permission_fix(&both, Some("~/bin/hq")).unwrap();
        assert!(
            fix.contains("under Screen Recording and Accessibility"),
            "{fix}"
        );
        assert!(fix.contains("remove it with −, add ~/bin/hq"), "{fix}");
        assert!(fix.contains("hq host reload"), "{fix}");
        assert!(!fix.contains("restart"), "{fix}");
    }

    #[test]
    fn what_is_not_a_permission_gets_no_advice() {
        assert_eq!(permission_fix(&["input"], None), None);
        assert_eq!(permission_fix(&[], None), None);
    }
}
