//! What a pane's events look like on their way to the window: plain JSON with the bytes as base64,
//! which is far smaller than an array of numbers for the heavy output a build or a log can make.

use super::session::PaneEvent;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Wire {
    pub pane: String,
    /// `scrollback`, `screen`, `out`, `exit` or `closed`.
    pub kind: &'static str,
    /// The bytes, base64, for `scrollback`, `screen` and `out`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rows: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cols: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

pub fn wire(pane: &str, event: &PaneEvent) -> Wire {
    let mut w = Wire {
        pane: pane.to_string(),
        kind: "",
        data: None,
        rows: None,
        cols: None,
        code: None,
        reason: None,
    };
    match event {
        PaneEvent::Scrollback { bytes } => {
            w.kind = "scrollback";
            w.data = Some(base64(bytes));
        }
        PaneEvent::Screen { rows, cols, bytes } => {
            w.kind = "screen";
            w.rows = Some(*rows);
            w.cols = Some(*cols);
            w.data = Some(base64(bytes));
        }
        PaneEvent::Out { bytes } => {
            w.kind = "out";
            w.data = Some(base64(bytes));
        }
        PaneEvent::Exit { code } => {
            w.kind = "exit";
            w.code = Some(*code);
        }
        PaneEvent::Closed { reason } => {
            w.kind = "closed";
            w.reason = Some(reason.clone());
        }
    }
    w
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 with padding.
pub fn base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard_vectors() {
        for (plain, coded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(plain.as_bytes()), coded);
        }
        assert_eq!(base64(&[0xff, 0xfe, 0xfd]), "//79");
    }

    #[test]
    fn each_event_says_what_it_is_and_leaves_out_what_it_is_not() {
        let out = serde_json::to_value(wire(
            "t1",
            &PaneEvent::Out {
                bytes: b"hi".to_vec(),
            },
        ))
        .unwrap();
        assert_eq!(
            out,
            serde_json::json!({"pane":"t1","kind":"out","data":"aGk="})
        );
        let screen = wire(
            "t1",
            &PaneEvent::Screen {
                rows: 24,
                cols: 80,
                bytes: vec![],
            },
        );
        assert_eq!(
            (screen.kind, screen.rows, screen.cols),
            ("screen", Some(24), Some(80))
        );
        let exit = serde_json::to_value(wire("t2", &PaneEvent::Exit { code: 3 })).unwrap();
        assert_eq!(
            exit,
            serde_json::json!({"pane":"t2","kind":"exit","code":3})
        );
        let closed = wire(
            "t2",
            &PaneEvent::Closed {
                reason: "gone".into(),
            },
        );
        assert_eq!(
            (closed.kind, closed.reason.as_deref()),
            ("closed", Some("gone"))
        );
    }
}
