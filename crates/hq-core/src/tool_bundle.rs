//! The source of a self-made tool, and the one digest that ties an approval to it.
//!
//! A self-made tool is a few small files and an interpreter. The owner reads the files on a card
//! and approves them; after that HQ runs them with no card, inside a sandbox on a computer. What
//! makes that safe is that the approval names the exact bytes: [`digest`] covers the interpreter,
//! the entry file and every file, and both HQ and the computer's host recompute it before a run, so
//! a file changed after approval runs nothing. This module is the shape and the digest only; it
//! has no I/O, so HQ and the host cannot disagree about either.
//!
//! The limits keep a tool readable on a phone: whatever does not fit on one card is a job for a
//! coding helper, not a self-made tool.

use sha2::{Digest, Sha256};

/// Files in one tool.
pub const MAX_FILES: usize = 4;
/// Bytes of source in one tool, all files together.
pub const MAX_BYTES: usize = 12 * 1024;
/// Lines of source in one tool, all files together.
pub const MAX_LINES: usize = 300;
/// Characters in one line. A longer line cannot be read on a card.
pub const MAX_LINE_CHARS: usize = 300;
/// Bytes of input a run takes on stdin.
pub const MAX_INPUT_BYTES: usize = 64 * 1024;
/// The programs a tool may be run with. Resolved on the computer that runs it, never by the model.
pub const INTERPRETERS: &[&str] = &["python3", "node", "bun", "sh"];

/// One file of a tool. Flat: a name, never a path.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SourceFile {
    pub name: String,
    pub content: String,
}

/// Whether `name` is a tool's name: lowercase words, digits, `-` and `_`, 2 to 32 characters,
/// starting with a letter.
pub fn valid_name(name: &str) -> bool {
    let len = name.chars().count();
    (2..=32).contains(&len)
        && name.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// Whether `name` is a file name a tool may have: one plain component, no dots up front, no
/// separators, so unpacking can never leave its folder.
pub fn valid_file_name(name: &str) -> bool {
    let len = name.chars().count();
    (1..=64).contains(&len)
        && !name.starts_with('.')
        && !name.contains("..")
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
}

/// A character that prints as nothing or reorders the text around it, so a line of code could
/// read as something other than what it is.
fn hidden(c: char) -> bool {
    (c.is_control() && c != '\n' && c != '\t')
        || matches!(
            c,
            '\u{00AD}'
                | '\u{115F}'..='\u{1160}'
                | '\u{180E}'
                | '\u{200B}'..='\u{200F}'
                | '\u{2028}'..='\u{202E}'
                | '\u{2060}'..='\u{2064}'
                | '\u{2066}'..='\u{2069}'
                | '\u{3164}'
                | '\u{FE00}'..='\u{FE0F}'
                | '\u{FEFF}'
        )
}

/// Why this source cannot be a tool, in words for the owner and the model, with the next step; or
/// `Ok` when its shape is fine. This checks shape and size only. It says nothing about whether
/// the code is wise: that is the owner's reading and the sandbox's job.
pub fn check(interpreter: &str, entry: &str, files: &[SourceFile]) -> Result<(), String> {
    if !INTERPRETERS.contains(&interpreter) {
        return Err(format!(
            "a tool runs with one of {}, not {interpreter:?}. Pick one of them",
            INTERPRETERS.join(", ")
        ));
    }
    if files.is_empty() || files.len() > MAX_FILES {
        return Err(format!(
            "a tool is between 1 and {MAX_FILES} files. Split a bigger job into two tools, or ask a coding helper to write it and register it"
        ));
    }
    let mut seen = std::collections::HashSet::new();
    for f in files {
        if !valid_file_name(&f.name) {
            return Err(format!(
                "{:?} is not a file name a tool may have: use a plain name such as tool.py",
                f.name
            ));
        }
        if !seen.insert(f.name.as_str()) {
            return Err(format!("{} is listed twice", f.name));
        }
    }
    if !files.iter().any(|f| f.name == entry) {
        return Err(format!(
            "the entry file {entry:?} is not one of the files. Name the file the interpreter starts"
        ));
    }
    let bytes: usize = files.iter().map(|f| f.content.len()).sum();
    let lines: usize = files.iter().map(|f| f.content.lines().count()).sum();
    if bytes > MAX_BYTES || lines > MAX_LINES {
        return Err(format!(
            "the source is {lines} lines and {bytes} bytes; a tool is at most {MAX_LINES} lines and {MAX_BYTES} bytes so it can be read on a phone. Split it into two tools, or ask a coding helper to write it and register it"
        ));
    }
    for f in files {
        if f.content.chars().any(hidden) {
            return Err(format!(
                "{} has a hidden or direction-changing character in it, which a card cannot show. Remove it",
                f.name
            ));
        }
        if f.content
            .lines()
            .any(|l| l.chars().count() > MAX_LINE_CHARS)
        {
            return Err(format!(
                "{} has a line longer than {MAX_LINE_CHARS} characters, which cannot be read on a card. Break it up",
                f.name
            ));
        }
    }
    Ok(())
}

/// The digest an approval names: SHA-256, lowercase hex, over the interpreter, the entry file and
/// every file in name order, each part length-prefixed so no two sources share a digest.
pub fn digest(interpreter: &str, entry: &str, files: &[SourceFile]) -> String {
    let mut sorted: Vec<&SourceFile> = files.iter().collect();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    let mut h = Sha256::new();
    let mut part = |bytes: &[u8]| {
        h.update((bytes.len() as u64).to_be_bytes());
        h.update(bytes);
    };
    part(interpreter.as_bytes());
    part(entry.as_bytes());
    for f in sorted {
        part(f.name.as_bytes());
        part(f.content.as_bytes());
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether `value` looks like a digest from [`digest`].
pub fn is_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, content: &str) -> SourceFile {
        SourceFile {
            name: name.into(),
            content: content.into(),
        }
    }

    #[test]
    fn names_are_plain_lowercase_words() {
        for ok in ["csv-tidy", "momo_sum", "ab", "a1"] {
            assert!(valid_name(ok), "{ok}");
        }
        for bad in [
            "",
            "a",
            "Tool",
            "1tool",
            "has space",
            "x/y",
            "../x",
            &"a".repeat(33),
        ] {
            assert!(!valid_name(bad), "{bad}");
        }
    }

    #[test]
    fn a_file_name_cannot_leave_its_folder() {
        for ok in ["tool.py", "helper_2.js", "run-it"] {
            assert!(valid_file_name(ok), "{ok}");
        }
        for bad in [
            "",
            ".hidden",
            "a/b",
            "..",
            "a..b",
            "a b",
            "/etc/passwd",
            "x\0",
        ] {
            assert!(!valid_file_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_small_tool_passes_and_every_limit_refuses_with_a_next_step() {
        let ok = vec![file("tool.py", "print(1)\n")];
        assert!(check("python3", "tool.py", &ok).is_ok());

        let e = check("perl", "tool.py", &ok).unwrap_err();
        assert!(e.contains("python3"), "{e}");
        let e = check("python3", "other.py", &ok).unwrap_err();
        assert!(e.contains("entry file"), "{e}");
        let many: Vec<_> = (0..5).map(|i| file(&format!("f{i}.py"), "x")).collect();
        let e = check("python3", "f0.py", &many).unwrap_err();
        assert!(e.contains("coding helper"), "{e}");
        let long = vec![file("tool.py", &"x = 1\n".repeat(MAX_LINES + 1))];
        let e = check("python3", "tool.py", &long).unwrap_err();
        assert!(e.contains("coding helper"), "{e}");
        let wide = vec![file("tool.py", &"x".repeat(MAX_LINE_CHARS + 1))];
        assert!(check("python3", "tool.py", &wide).is_err());
        let twice = vec![file("a.py", "x"), file("a.py", "y")];
        assert!(check("python3", "a.py", &twice).is_err());
        let sneaky = vec![file("tool.py", "print('a\u{202E}b')")];
        let e = check("python3", "tool.py", &sneaky).unwrap_err();
        assert!(e.contains("hidden"), "{e}");
        let ctrl = vec![file("tool.py", "print(1)\x1b[2J")];
        assert!(check("python3", "tool.py", &ctrl).is_err());
        let tabs = vec![file("tool.py", "if x:\n\tprint(1)\n")];
        assert!(check("python3", "tool.py", &tabs).is_ok());
    }

    #[test]
    fn the_digest_covers_every_part_and_ignores_file_order() {
        let a = vec![file("a.py", "1"), file("b.py", "2")];
        let swapped = vec![file("b.py", "2"), file("a.py", "1")];
        let base = digest("python3", "a.py", &a);
        assert!(is_digest(&base));
        assert_eq!(base, digest("python3", "a.py", &swapped));
        assert_ne!(base, digest("node", "a.py", &a));
        assert_ne!(base, digest("python3", "b.py", &a));
        assert_ne!(
            base,
            digest("python3", "a.py", &[file("a.py", "1"), file("b.py", "3")])
        );
        assert_ne!(
            base,
            digest("python3", "a.py", &[file("a.py", "1"), file("c.py", "2")])
        );
        // Moving a byte across a boundary is a different source.
        assert_ne!(
            digest("python3", "a", &[file("ab", "c")]),
            digest("python3", "a", &[file("a", "bc")])
        );
    }

    #[test]
    fn a_digest_has_a_fixed_shape() {
        assert!(!is_digest(""));
        assert!(!is_digest(&"A".repeat(64)));
        assert!(!is_digest(&"a".repeat(63)));
        assert!(is_digest(&"a".repeat(64)));
    }
}
