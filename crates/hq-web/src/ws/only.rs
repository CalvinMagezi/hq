//! A socket that only says when what waits for the owner may have changed: `/ws?only=waiting`.
//! A device that watches this HQ from elsewhere (a phone signed in to it, a Mac beside a phone hub)
//! opens one, so it hears of an approval at once without receiving every chat reply on the way.
//! It then reads the pending list itself; the frames carry no words of anyone's.

/// The frame types that mean the pending list may have moved. `stream_lag` is here because a
/// socket that fell behind cannot know what it missed.
const WAITING: [&str; 4] = [
    "inbox:change",
    "notification:badge_count",
    "notification:resolved",
    "stream_lag",
];

#[derive(serde::Deserialize, Default)]
pub struct SocketQuery {
    only: Option<String>,
}

impl SocketQuery {
    /// Whether this socket asked for the waiting frames alone.
    pub(super) fn waiting_only(&self) -> bool {
        self.only.as_deref() == Some("waiting")
    }
}

pub(super) fn is_waiting(frame: &str) -> bool {
    #[derive(serde::Deserialize)]
    struct Head<'a> {
        #[serde(rename = "type", borrow)]
        kind: std::borrow::Cow<'a, str>,
    }
    serde_json::from_str::<Head>(frame).is_ok_and(|h| WAITING.contains(&h.kind.as_ref()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_frames_about_what_waits_pass() {
        for frame in [
            r#"{"type":"inbox:change"}"#,
            r#"{"type":"notification:badge_count","unread_count":1}"#,
            r#"{"type":"notification:resolved","id":"v1"}"#,
            r#"{"type":"stream_lag","skipped":3}"#,
        ] {
            assert!(is_waiting(frame), "{frame}");
        }
        for frame in [
            r#"{"type":"notes:change"}"#,
            r#"{"type":"text","content":"inbox:change"}"#,
            "not json",
        ] {
            assert!(!is_waiting(frame), "{frame}");
        }
    }

    #[test]
    fn a_socket_gets_everything_unless_it_asks() {
        assert!(!SocketQuery::default().waiting_only());
        let asked = SocketQuery {
            only: Some("waiting".into()),
        };
        assert!(asked.waiting_only());
    }
}
