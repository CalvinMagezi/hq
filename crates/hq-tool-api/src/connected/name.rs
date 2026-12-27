//! What the name of a tool says it does. English verbs only; a name with none of these says nothing.

/// What a name says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Says {
    Looks,
    /// Moves, labels or archives what the owner already has.
    Tidies,
    /// Adds or changes something of the owner's.
    Writes,
    Drafts,
    /// Sends, shares, deletes, spends, or changes who may do what.
    Acts,
    /// Leads with a word that is a thing as often as a deed ("comment", "post", "order").
    Perhaps,
    /// Runs another tool, or whatever it is given.
    Runs,
    Nothing,
}

const LOOKS: &[&str] = &[
    "get", "list", "search", "find", "read", "fetch", "view", "show", "describe", "lookup",
    "query", "browse", "preview", "discover", "retrieve", "count", "whoami", "inspect", "explain",
    "download",
];
/// Endings that say as much when the name has no verb: `user-info`.
const LOOKS_AT: &[&str] = &["info", "status", "schema", "stats", "help"];
/// What a look at a deed's own record ends with: `list_send_mail_details`.
const RECORDS: &[&str] = &["details", "info", "status"];
const TIDIES: &[&str] = &[
    "move",
    "mark",
    "unmark",
    "label",
    "unlabel",
    "tag",
    "untag",
    "flag",
    "unflag",
    "star",
    "unstar",
    "pin",
    "unpin",
    "archive",
    "unarchive",
    "categorize",
    "categorise",
    "organize",
    "organise",
    "rename",
    "reorder",
    "sort",
    "snooze",
    "unsnooze",
    "complete",
    "uncomplete",
    "restore",
    "untrash",
];
const WRITES: &[&str] = &[
    "create",
    "add",
    "update",
    "edit",
    "write",
    "save",
    "append",
    "set",
    "upload",
    "make",
    "modify",
    "change",
    "copy",
    "duplicate",
    "reschedule",
];
/// Deeds, never things.
const ACTS: &[&str] = &[
    "send",
    "resend",
    "publish",
    "unpublish",
    "notify",
    "invite",
    "respond",
    "delete",
    "remove",
    "trash",
    "purge",
    "expunge",
    "destroy",
    "erase",
    "drop",
    "wipe",
    "clear",
    "empty",
    "reset",
    "truncate",
    "overwrite",
    "replace",
    "revoke",
    "merge",
    "deploy",
    "pay",
    "buy",
    "purchase",
    "withdraw",
    "donate",
    "subscribe",
    "unsubscribe",
    "approve",
    "reject",
    "accept",
    "decline",
    "cancel",
    "disable",
    "enable",
    "block",
    "unblock",
    "grant",
    "assign",
    "unassign",
    "submit",
    "disconnect",
    "leave",
    "kick",
    "ban",
    "deliver",
];
/// Deeds that are things as often.
const PERHAPS: &[&str] = &[
    "share",
    "reply",
    "forward",
    "post",
    "comment",
    "order",
    "charge",
    "refund",
    "transfer",
    "checkout",
    "book",
    "tweet",
    "broadcast",
    "schedule",
];
const RUNS: &[&str] = &["execute", "exec", "run", "call", "invoke", "perform"];
const JOINS: &[&str] = &["and", "or", "then"];
const LABELS: &[&str] = &["label", "tag", "star", "flag", "category"];
/// What makes adding or changing it an act: others hear of it or see it, it lets somebody in, it sends
/// or deletes the owner's things later by itself, it goes out with what the owner sends, it goes live,
/// or it costs money.
const REACHING: &[&str] = &[
    "comment",
    "message",
    "reply",
    "invite",
    "invitation",
    "member",
    "user",
    "guest",
    "attendee",
    "collaborator",
    "permission",
    "role",
    "access",
    "share",
    "sharing",
    "link",
    "policy",
    "restriction",
    "webhook",
    "hook",
    "forward",
    "forwarding",
    "alias",
    "delegate",
    "vacation",
    "responder",
    "filter",
    "rule",
    "domain",
    "dns",
    "hosting",
    "dkim",
    "deployment",
    "release",
    "env",
    "environment",
    "token",
    "key",
    "secret",
    "password",
    "credential",
    "payment",
    "purchase",
    "order",
    "invoice",
    "charge",
    "refund",
    "transfer",
    "subscription",
    "payout",
    "transaction",
    "campaign",
    "issue",
    "pull",
    "pr",
    "repo",
    "repository",
    "gist",
    "post",
    "tweet",
    "article",
    "story",
    "broadcast",
    "announcement",
    "group",
    "team",
    "ip",
    "allowed",
    "allowlist",
    "account",
    "setting",
    "config",
    "storage",
    "migration",
    "function",
    "sql",
    "owner",
    "public",
    "visibility",
    // Runs later with nobody there.
    "cleanup",
    "retention",
    "schedule",
    "job",
    "cron",
    "trigger",
    "workflow",
    "automation",
    "generator",
    // Goes out on later mail, or changes what that mail shows.
    "signature",
    "display",
    "trusted",
];
/// The same for what is moved, marked or finished.
const REACHING_TIDIED: &[&str] = &[
    "permission",
    "role",
    "access",
    "policy",
    "owner",
    "ownership",
    "member",
    "user",
    "domain",
    "payment",
    "purchase",
    "order",
    "transaction",
    "checkout",
];
const PEOPLE_KEYS: &[&str] = &[
    "cc",
    "bcc",
    "assign",
    "assignee",
    "assignees",
    "responsible",
    "notify",
    "notifications",
    "invite",
    "invitees",
    "share",
    "shared",
    "sharing",
    "recipient",
    "recipients",
    "attendee",
    "attendees",
    "guest",
    "guests",
    "participants",
    "member",
    "members",
    "public",
    "visibility",
    "mention",
    "mentions",
    "collaborator",
    "collaborators",
    "follower",
    "followers",
    "subscriber",
    "subscribers",
    "permission",
    "permissions",
    "reviewer",
    "reviewers",
    "webhook",
    "forward",
];
/// A word of a key that makes a save go out, now or later.
const SEND_SWITCHES: &[&str] = &[
    "send",
    "publish",
    "published",
    "notify",
    "forward",
    "broadcast",
    "deliver",
    "delivery",
];
/// What a `mode` or a `status` holds when saving it sends or publishes.
const SENDING_VALUES: &[&str] = &[
    "send",
    "sent",
    "publish",
    "published",
    "schedule",
    "scheduled",
];

/// The words of a name, lower case: `ZohoMail_sendEmail` is zoho, mail, send, email.
pub fn words(name: &str) -> Vec<String> {
    let chars: Vec<char> = name.chars().take(200).collect();
    let mut out: Vec<String> = vec![String::new()];
    for (i, c) in chars.iter().enumerate() {
        if !c.is_alphanumeric() {
            out.push(String::new());
            continue;
        }
        let before = i.checked_sub(1).map(|p| chars[p]);
        let starts = c.is_uppercase()
            && before.is_some_and(|b| {
                b.is_lowercase()
                    || b.is_numeric()
                    || b.is_uppercase() && chars.get(i + 1).is_some_and(|n| n.is_lowercase())
            });
        if starts {
            out.push(String::new());
        }
        if let Some(last) = out.last_mut() {
            last.extend(c.to_lowercase());
        }
    }
    out.retain(|w| !w.is_empty());
    out
}

/// A key with its case and separators taken out: `tool_name`, `toolName` and `tool-name` are one.
pub(super) fn squeezed(key: &str) -> String {
    words(key).concat()
}

pub(super) fn is_compound(s: &str) -> bool {
    s.len() <= 80 && !s.contains(char::is_whitespace) && words(s).len() > 1
}

pub(super) fn is_about_people(key: &str) -> bool {
    let words = words(key);
    // "toAddress" is a person; "add_to_project" is not.
    words.first().is_some_and(|w| w == "to")
        || words.iter().any(|w| PEOPLE_KEYS.contains(&w.as_str()))
}

/// `send`, `isSendAndArchive`, `scheduleTime`: any word of the key, not only the first.
pub(super) fn is_a_send_switch(key: &str) -> bool {
    words(key)
        .iter()
        .any(|w| SEND_SWITCHES.contains(&w.as_str()) || w.starts_with("schedul"))
}

/// `mode: "sendReply"` or `post_status: "publish"`.
pub(super) fn is_a_sending_value(key: &str, value: &str) -> bool {
    words(key)
        .last()
        .is_some_and(|w| matches!(w.as_str(), "mode" | "status" | "state"))
        && words(value)
            .iter()
            .any(|w| SENDING_VALUES.contains(&w.as_str()))
}

/// `draft` or `isDraft`, which publishes when it is false.
pub(super) fn is_a_draft_switch(key: &str) -> bool {
    let words = words(key);
    words == ["draft"] || words == ["is", "draft"]
}

/// Whether a tool with this name is handed a query to run.
pub(super) fn takes_a_query(name: &str) -> bool {
    words(name)
        .iter()
        .any(|w| matches!(w.as_str(), "sql" | "query" | "database" | "db" | "graphql"))
}

/// Whether a query changes something rather than reads.
pub(super) fn query_changes(text: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric()).any(|w| {
        matches!(
            w.to_ascii_lowercase().as_str(),
            "insert"
                | "update"
                | "delete"
                | "drop"
                | "alter"
                | "truncate"
                | "grant"
                | "revoke"
                | "create"
                | "merge"
                | "mutation"
                | "call"
        )
    })
}

fn singular(word: &str) -> String {
    let cut = |end: &str, put: &str| word.strip_suffix(end).map(|w| format!("{w}{put}"));
    cut("ies", "y")
        .or_else(|| {
            word.strip_suffix('s')
                .filter(|w| !w.ends_with('s'))
                .map(str::to_string)
        })
        .unwrap_or_else(|| word.to_string())
}

fn verb(word: &str) -> Option<Says> {
    [
        (LOOKS, Says::Looks),
        (TIDIES, Says::Tidies),
        (WRITES, Says::Writes),
        (&["draft"], Says::Drafts),
        (ACTS, Says::Acts),
        (PERHAPS, Says::Perhaps),
        (RUNS, Says::Runs),
    ]
    .into_iter()
    .find(|(list, _)| list.contains(&word))
    .map(|(_, says)| says)
}

/// Where the word a person would call the deed stands: "send" in `comment_send`.
pub(super) fn deed_at(words: &[String]) -> Option<usize> {
    let sure = |w: &String| verb(w).is_some_and(|v| v != Says::Perhaps);
    words
        .iter()
        .position(sure)
        .or_else(|| words.iter().position(|w| verb(w).is_some()))
}

pub(super) fn says(name: &str) -> Says {
    let words = words(name);
    let Some(at) = words.iter().position(|w| verb(w).is_some()) else {
        let ends = words.last().is_some_and(|w| LOOKS_AT.contains(&w.as_str()));
        return if ends { Says::Looks } else { Says::Nothing };
    };
    let first = verb(&words[at]).unwrap_or(Says::Nothing);
    let rest = &words[at + 1..];
    // "filter_create": a name that ends with its verb says its thing just before it.
    let things_at = match rest {
        [] => &words[at.saturating_sub(1)..at],
        _ => rest,
    };
    let about = |things: &[&str]| {
        things_at
            .iter()
            .any(|w| things.contains(&w.as_str()) || things.contains(&singular(w).as_str()))
    };
    // "search_and_send", "list_add_member", "draft_send": a deed later in the name counts.
    let joined = |j: usize| j > 0 && JOINS.contains(&rest[j - 1].as_str());
    let of_a_record = first == Says::Looks
        && matches!(words[at].as_str(), "get" | "list")
        && rest.last().is_some_and(|w| RECORDS.contains(&w.as_str()));
    let deed_later = rest.iter().enumerate().any(|(j, w)| match verb(w) {
        Some(Says::Acts) => !of_a_record || joined(j),
        Some(Says::Perhaps | Says::Runs) => joined(j),
        _ => false,
    });
    let takes_a_label_off = matches!(words[at].as_str(), "remove" | "delete")
        && rest
            .first()
            .is_some_and(|w| LABELS.contains(&singular(w).as_str()))
        && rest.iter().any(|w| w == "from");
    match first {
        Says::Acts if takes_a_label_off => Says::Tidies,
        // "list_share" shares a list; "get_share" reads one.
        Says::Looks
            if deed_later
                || words[at] == "list"
                    && rest.last().is_some_and(|w| verb(w) == Some(Says::Perhaps)) =>
        {
            Says::Acts
        }
        Says::Looks if rest.iter().any(|w| verb(w) == Some(Says::Writes)) => {
            with_things(Says::Writes, &about)
        }
        Says::Runs | Says::Looks | Says::Perhaps => first,
        _ if deed_later => Says::Acts,
        Says::Writes if rest.iter().any(|w| singular(w) == "draft") => Says::Drafts,
        // "update_message_labels" tidies; "update_message" changes what somebody reads.
        Says::Writes if about(LABELS) => Says::Tidies,
        _ => with_things(first, &about),
    }
}

fn with_things(says: Says, about: &dyn Fn(&[&str]) -> bool) -> Says {
    match says {
        Says::Writes if about(REACHING) => Says::Acts,
        Says::Tidies if about(REACHING_TIDIED) => Says::Acts,
        _ => says,
    }
}
