//! The folder chooser for a new space: the Mac's own "choose a folder" panel, so a folder is picked
//! in Finder's window instead of typed as a path. It is shown by `osascript`, as the notices are,
//! so no native code and no extra permission. The start folder travels as an argument, never inside
//! the script.

use std::path::{Path, PathBuf};

/// What the panel gave back. `None` is a cancel, which is not an error.
pub fn choose_folder(start: &Path) -> Result<Option<PathBuf>, String> {
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("osascript")
            .args([
                "-e",
                "on run argv",
                "-e",
                "set start to POSIX file (item 2 of argv)",
                "-e",
                "POSIX path of (choose folder with prompt (item 1 of argv) default location start)",
                "-e",
                "end run",
            ])
            .arg("Choose a folder for the new space")
            .arg(start)
            .output()
            .map_err(|e| {
                format!(
                    "could not open the folder panel: {}",
                    crate::plain::io_words(&e)
                )
            })?;
        parse(
            out.status.success(),
            &String::from_utf8_lossy(&out.stdout),
            &String::from_utf8_lossy(&out.stderr),
        )
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = start;
        Err("the folder panel is only built for macOS; type the path instead".into())
    }
}

/// `osascript`'s answer as a result. A cancelled panel ends the script with error -128.
pub fn parse(ok: bool, stdout: &str, stderr: &str) -> Result<Option<PathBuf>, String> {
    if !ok {
        if stderr.contains("-128") || stderr.to_lowercase().contains("canceled") {
            return Ok(None);
        }
        return Err(format!("the folder panel failed: {}", stderr.trim()));
    }
    let path = stdout.trim();
    if path.is_empty() {
        return Ok(None);
    }
    // The panel answers with a trailing slash; a space stores the folder without one.
    let path = if path.len() > 1 {
        path.trim_end_matches('/')
    } else {
        path
    };
    Ok(Some(PathBuf::from(path)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chosen_folder_loses_the_trailing_slash() {
        assert_eq!(
            parse(true, "/Users/me/code/\n", "").unwrap(),
            Some(PathBuf::from("/Users/me/code"))
        );
        assert_eq!(parse(true, "/\n", "").unwrap(), Some(PathBuf::from("/")));
    }

    #[test]
    fn a_cancel_is_not_an_error() {
        let said = "execution error: User canceled. (-128)";
        assert_eq!(parse(false, "", said).unwrap(), None);
        assert_eq!(parse(true, "  \n", "").unwrap(), None);
    }

    #[test]
    fn any_other_failure_says_so() {
        let err = parse(false, "", "some other trouble").unwrap_err();
        assert!(err.contains("some other trouble"));
    }
}
