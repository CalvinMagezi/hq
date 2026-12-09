//! Plain words for errors the operating system hands back, so a window never shows
//! "No such file or directory (os error 2)". Each line says what is wrong and, where it can,
//! what to do next. Leaf module: no HQ types, nothing to start.

use std::io;
use std::path::Path;

/// One operating-system error: its numbers (macOS then Linux), the text Rust prints for it, and
/// the words to show instead.
struct Known {
    codes: &'static [i32],
    text: &'static str,
    plain: &'static str,
}

const KNOWN: &[Known] = &[
    Known {
        codes: &[1],
        text: "Operation not permitted",
        plain: "macOS did not allow that. Check System Settings, Privacy and Security",
    },
    Known {
        codes: &[2],
        text: "No such file or directory",
        plain: "a file or folder HQ needs is not there",
    },
    Known {
        codes: &[13],
        text: "Permission denied",
        plain: "this Mac did not give HQ permission for that file or folder",
    },
    Known {
        codes: &[17],
        text: "File exists",
        plain: "something with that name is already there",
    },
    Known {
        codes: &[20],
        text: "Not a directory",
        plain: "a folder was expected but it is a file",
    },
    Known {
        codes: &[21],
        text: "Is a directory",
        plain: "a file was expected but it is a folder",
    },
    Known {
        codes: &[24, 23],
        text: "Too many open files",
        plain: "this Mac has too many files open. Close some apps and try again",
    },
    Known {
        codes: &[28],
        text: "No space left on device",
        plain: "this Mac's disk is full. Free some space and try again",
    },
    Known {
        codes: &[30],
        text: "Read-only file system",
        plain: "that disk is read only",
    },
    Known {
        codes: &[32],
        text: "Broken pipe",
        plain: "the other side closed the connection",
    },
    Known {
        codes: &[66, 39],
        text: "Directory not empty",
        plain: "that folder still has things in it",
    },
    Known {
        codes: &[48, 98],
        text: "Address already in use",
        plain: "another program is already using that port",
    },
    Known {
        codes: &[51, 101],
        text: "Network is unreachable",
        plain: "this Mac is not on a network right now",
    },
    Known {
        codes: &[54, 104],
        text: "Connection reset by peer",
        plain: "the connection dropped",
    },
    Known {
        codes: &[60, 110],
        text: "Operation timed out",
        plain: "no answer came in time",
    },
    Known {
        codes: &[61, 111],
        text: "Connection refused",
        plain: "nothing is listening there",
    },
    Known {
        codes: &[63, 36],
        text: "File name too long",
        plain: "that name is too long",
    },
];

/// What `hq_host::ClientError::Unreachable` starts with.
const HOST_UNREACHABLE: &str = "host unreachable";
const HOST_DOWN: &str =
    "The terminal host is not answering. Use Start it in the sidebar, or open the app again.";

/// Rewrites every raw operating-system error inside `raw`: the known ones become plain words, any
/// other loses its "(os error N)" tail. Text with no such error comes back unchanged.
pub fn words(raw: &str) -> String {
    // The terminal host's socket is gone or refuses: the cause underneath is a file or a port, which
    // helps no one. Say what it means and what to press.
    if raw.contains(HOST_UNREACHABLE) {
        return HOST_DOWN.to_string();
    }
    let mut out = raw.to_string();
    for known in KNOWN {
        for code in known.codes {
            let raw_form = format!("{} (os error {code})", known.text);
            if out.contains(&raw_form) {
                out = out.replace(&raw_form, known.plain);
            }
        }
    }
    // What is left: an error with no entry above. Keep Rust's own text, drop the number.
    while let Some(at) = out.find(" (os error ") {
        let rest = &out[at + " (os error ".len()..];
        match rest.find(')') {
            Some(end) if rest[..end].bytes().all(|b| b.is_ascii_digit()) => {
                let cut = at + " (os error ".len() + end + 1;
                out.replace_range(at..cut, "");
            }
            _ => break,
        }
    }
    out
}

/// Words for an `io::Error`.
pub fn io_words(e: &io::Error) -> String {
    words(&e.to_string())
}

/// Why starting `program` failed, in words that name the program and the way out.
pub fn spawn_words(program: &Path, e: &io::Error) -> String {
    let name = program.display();
    match e.kind() {
        io::ErrorKind::NotFound => format!(
            "HQ's program is not at {name}. Reinstall HQ, or choose its program in HQ Hub's settings."
        ),
        io::ErrorKind::PermissionDenied => format!(
            "this Mac will not let HQ run {name}. Check that the file is allowed to run, then try again."
        ),
        _ => format!("could not run {name}: {}", io_words(e)),
    }
}

/// Why `path` could not be prepared or written, naming the folder.
pub fn path_words(path: &Path, e: &io::Error) -> String {
    format!("{}: {}", path.display(), io_words(e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_known_error_gets_words_not_a_number() {
        let e = io::Error::from_raw_os_error(2);
        let said = io_words(&e);
        assert!(!said.contains("os error"), "{said}");
        assert!(said.contains("not there"), "{said}");
    }

    #[test]
    fn the_same_error_inside_a_longer_message() {
        let said = words("/opt/example/bin/hq: No such file or directory (os error 2)");
        assert_eq!(
            said,
            "/opt/example/bin/hq: a file or folder HQ needs is not there"
        );
    }

    #[test]
    fn an_unknown_error_loses_only_its_number() {
        assert_eq!(
            words("Exec format error (os error 8) and Bad file descriptor (os error 9)"),
            "Exec format error and Bad file descriptor"
        );
    }

    #[test]
    fn text_without_an_os_error_is_left_alone() {
        let s = "the terminal host did not answer (os error is not here)";
        assert_eq!(words(s), s);
    }

    #[test]
    fn an_unreachable_host_says_what_to_press() {
        let said = words("host unreachable: No such file or directory (os error 2)");
        assert!(said.contains("Start it"), "{said}");
        assert!(
            !said.contains("os error") && !said.contains("directory"),
            "{said}"
        );
    }

    #[test]
    fn a_missing_program_says_where_and_what_to_do() {
        let e = io::Error::from_raw_os_error(2);
        let said = spawn_words(Path::new("/opt/example/bin/hq"), &e);
        assert!(said.contains("/opt/example/bin/hq"), "{said}");
        assert!(said.contains("Reinstall"), "{said}");
        assert!(!said.contains("os error"), "{said}");
    }

    #[test]
    fn a_program_that_may_not_run_says_so() {
        let e = io::Error::from_raw_os_error(13);
        let said = spawn_words(Path::new("/x/hq"), &e);
        assert!(said.contains("will not let HQ run"), "{said}");
    }
}
