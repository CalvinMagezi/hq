//! Shows a folder in the system's file manager: Finder on a Mac. The folder travels as an
//! argument, never inside a script.

use std::path::Path;

pub fn show_folder(folder: &Path) -> Result<(), String> {
    if !folder.is_dir() {
        return Err(format!("{} is not a folder any more", folder.display()));
    }
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(opener)
        .arg(folder)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("could not open the folder: {}", crate::plain::io_words(&e)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_that_is_gone_is_said_so_and_nothing_is_started() {
        let err = show_folder(Path::new("/definitely/not/here")).unwrap_err();
        assert!(err.contains("not a folder any more"));
    }
}
