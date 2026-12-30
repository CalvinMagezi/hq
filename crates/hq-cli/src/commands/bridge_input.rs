//! What a person types while two machines pair.

use std::io::{BufRead, IsTerminal, Read, Write};

use anyhow::Result;

/// A pasted link is a few hundred characters; this is far more than any ticket.
const LINK_READ_MAX: u64 = 4_096;

/// The person types the digits shown on the other device, so a habitual "y" cannot pair it.
pub(crate) async fn typed_digits_match(expected: &str) -> bool {
    print!(
        "Type the {} digits shown on the other device (empty to decline): ",
        expected.len()
    );
    let _ = std::io::stdout().flush();
    let expected = expected.to_string();
    tokio::task::spawn_blocking(move || {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).ok();
        line.trim() == expected
    })
    .await
    .unwrap_or(false)
}

pub(crate) fn read_link(arg: Option<String>) -> Result<String> {
    match arg.as_deref() {
        Some(link) if link != "-" => Ok(link.to_string()),
        _ => {
            // One line: a person pastes the link and presses Enter, without an end of input.
            if std::io::stdin().is_terminal() {
                eprintln!("Paste the pairing link, then press Enter:");
            }
            let mut text = String::new();
            std::io::stdin()
                .lock()
                .take(LINK_READ_MAX)
                .read_line(&mut text)?;
            Ok(text)
        }
    }
}
