//! Who sent each mail a connected tool has shown, and what it was about, so a card that asks to
//! reply to or forward one can say which. Read from the service's own answers, never from a model.
//! Kept in memory only: after a restart a card says HQ has not seen the mail.

use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex};

use serde_json::Value;

const MAX_MAILS: usize = 2_000;
const MAX_CHARS: usize = 300;
/// How deep into an answer a mail is looked for.
const MAX_DEPTH: usize = 8;

/// The sender and subject of one mail.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mail {
    pub from: String,
    pub subject: String,
}

#[derive(Default)]
struct Store {
    mails: HashMap<String, Mail>,
    order: VecDeque<String>,
}

static SEEN: LazyLock<Mutex<Store>> = LazyLock::new(Default::default);

fn key(server: &str, id: &str) -> String {
    format!("{server}\n{id}")
}

fn text<'a>(map: &'a serde_json::Map<String, Value>, names: &[&str]) -> Option<&'a str> {
    names.iter().find_map(|n| map.get(*n)?.as_str())
}

fn walk(v: &Value, depth: usize, out: &mut Vec<(String, Mail)>) {
    if depth > MAX_DEPTH {
        return;
    }
    match v {
        Value::Object(map) => {
            let id = match map.get("messageId") {
                Some(Value::String(s)) => Some(s.clone()),
                Some(Value::Number(n)) => Some(n.to_string()),
                _ => None,
            };
            let subject = text(map, &["subject"]);
            let from = text(map, &["fromAddress", "from", "sender"]);
            if let Some(id) = id
                && (subject.is_some() || from.is_some())
            {
                let cut = |s: Option<&str>| s.unwrap_or_default().chars().take(MAX_CHARS).collect();
                out.push((
                    id,
                    Mail {
                        from: cut(from),
                        subject: cut(subject),
                    },
                ));
            }
            map.values().for_each(|v| walk(v, depth + 1, out));
        }
        Value::Array(list) => list.iter().for_each(|v| walk(v, depth + 1, out)),
        _ => {}
    }
}

/// Keeps every mail named in an answer of `server`.
pub fn remember(server: &str, answer: &Value) {
    let mut found = Vec::new();
    walk(answer, 0, &mut found);
    if found.is_empty() {
        return;
    }
    let Ok(mut store) = SEEN.lock() else {
        return;
    };
    for (id, mail) in found {
        let k = key(server, &id);
        if store.mails.insert(k.clone(), mail).is_none() {
            store.order.push_back(k);
        }
        while store.order.len() > MAX_MAILS {
            if let Some(old) = store.order.pop_front() {
                store.mails.remove(&old);
            }
        }
    }
}

/// The mail `id` of `server`, when an answer has named it.
pub fn get(server: &str, id: &str) -> Option<Mail> {
    SEEN.lock().ok()?.mails.get(&key(server, id)).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_listed_mail_is_known_by_its_id_and_server() {
        remember(
            "mail_a",
            &json!({"data": [{"messageId": "17", "subject": "Lunch", "fromAddress": "sam@example.com"},
                             {"messageId": 18, "sender": "ada@example.com"},
                             {"messageId": "19"}]}),
        );
        assert_eq!(get("mail_a", "17").unwrap().subject, "Lunch");
        assert_eq!(get("mail_a", "18").unwrap().from, "ada@example.com");
        assert_eq!(get("mail_a", "19"), None);
        assert_eq!(get("mail_b", "17"), None);
    }
}
