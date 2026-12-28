//! Control limited to one app. A call that names `app` goes to the computer's `screen.app_*`
//! methods, which answer for that app's windows and nothing else (`hq_screen`'s `only.rs`), and
//! the yes it asks for is for that app: the card says so, and the control it opens reaches no
//! other. While that is the only control of a screen, a call that leaves `app` out is turned down
//! instead of quietly seeing the whole screen.

use serde_json::Value;

use super::*;

/// Longest app name asked about.
const MAX_NAME_CHARS: usize = 60;

/// The app this call is limited to, or empty for the whole screen.
pub(super) fn app_of(args: &Value) -> String {
    arg_str(args, "app").trim().to_string()
}

/// How a grant holds an app's name: letters and digits, without case, as the computer compares it.
pub(super) fn key_of(app: &str) -> String {
    app.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// What is wrong with the app named, whoever names it.
pub(super) fn shape_refusal(args: &Value) -> Option<String> {
    let app = app_of(args);
    if args.get("app").is_none_or(Value::is_null) {
        return None;
    }
    if key_of(&app).is_empty()
        || app.chars().count() > MAX_NAME_CHARS
        || app.starts_with('-')
        || app.contains(['/', '\\'])
        || app.chars().any(char::is_control)
    {
        return Some("`app` is an app's name as its window or menu writes it".into());
    }
    if host_of(args) == phone_app::HOST || !phone_of(args).is_empty() {
        return Some("`app` limits a computer's screen: leave it out on a phone".into());
    }
    None
}

/// Why `who` may not leave `app` out here: what they hold of this screen is one app.
pub(super) fn left_out(who: &str, args: &Value) -> Option<String> {
    let action = action_of(args);
    if !matches!(action.as_str(), "look" | "read" | "act") || !app_of(args).is_empty() {
        return None;
    }
    let seat = seat(args);
    let held: Vec<String> = {
        let now = Instant::now();
        let grants = grants();
        let open = grants
            .iter()
            .filter(|((holder, at, _), until)| holder == who && *at == seat && **until > now);
        let apps: Vec<String> = open.map(|((_, _, app), _)| app.clone()).collect();
        // With the whole screen open too there is nothing to hold them to.
        if apps.iter().any(String::is_empty) {
            return None;
        }
        apps
    };
    let held = held.first()?;
    Some(format!(
        "your control of that screen is one app: pass `app` (\"{held}\"). For the whole screen, `stop` first."
    ))
}

/// The screen, and the app on it when there is one, for a card.
pub(super) fn place_words(args: &Value) -> String {
    let screen = screen_words(args);
    match app_of(args) {
        app if app.is_empty() => screen,
        app => format!("{} on {screen}", outside::one_line(&app, MAX_NAME_CHARS)),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hq_db::Database;
    use serde_json::json;

    use super::*;

    fn act(host: &str, app: &str) -> Value {
        json!({"action": "act", "host": host, "app": app,
               "actions": [{"type": "key", "key": "tab"}]})
    }

    #[test]
    fn a_yes_for_one_app_opens_that_app_and_nothing_wider() {
        let _turn = my_turn();
        let host = "one-app";
        let card = act(host, "Safari");
        assert!(needs_owner_card(&card));
        assert_eq!(
            title(&card),
            "HQ wants to use Safari on one-app for 30 minutes"
        );
        assert!(summary(&card).contains(&("Only", "Safari".to_string())));
        assert!(describe(&card).contains("click and type in Safari on one-app"));
        assert!(permit(&card, true, false).is_ok());

        // The name as the computer compares it, not letter for letter.
        assert!(!needs_owner_card(&act(host, "safari ")));
        assert!(needs_owner_card(&act(host, "Terminal")));
        // Leaving the app out sees nothing and asks for nothing: it is turned down.
        for action in ["look", "read", "act"] {
            let mut bare = act(host, "Safari");
            bare.as_object_mut().unwrap().remove("app");
            bare["action"] = json!(action);
            let why = refusal(&bare).unwrap();
            assert!(why.contains("\"safari\""), "{why}");
            assert!(!needs_owner_card(&bare));
        }
        // Another computer is not held to it.
        assert!(refusal(&json!({"action": "look", "host": "elsewhere"})).is_none());

        // Stopping gives it back, and then the whole screen can be asked for.
        run(
            &json!({"action": "stop", "host": host}),
            false,
            false,
            Path::new("/nowhere"),
        )
        .unwrap();
        assert!(needs_owner_card(&act(host, "Safari")));
        // A yes for the whole screen covers any app on it.
        open(OWN, host, "");
        assert!(!needs_owner_card(&act(host, "Terminal")));
        assert!(refusal(&json!({"action": "look", "host": host})).is_none());
        close(host);
    }

    #[test]
    fn a_name_that_is_no_name_and_a_phone_are_turned_down() {
        for bad in ["", "  ", "-a", "/Applications/x.app", "a\nb"] {
            assert!(refusal(&act("desk", bad)).is_some(), "{bad:?}");
        }
        let mut phone = act("desk", "Chrome");
        phone["phone"] = json!("R58AB12");
        assert!(refusal(&phone).unwrap().contains("leave it out"));
        assert!(refusal(&act(phone_app::HOST, "Chrome")).is_some());
    }

    /// Every look, read and step of a limited call goes to the methods that answer for one app.
    /// An older computer has none of them, so it can show nothing more than was asked.
    #[test]
    fn a_limited_call_only_ever_uses_the_one_app_methods() {
        let _turn = my_turn();
        open(OWN, "limited", "Safari");
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let log = asked.clone();
        let target = Target::Scripted(Box::new(move |method, params| {
            assert_eq!(params["app"], "Safari", "{method}");
            log.lock().unwrap().push(method.to_string());
            Ok(match method {
                "screen.app_look" => json!({"jpeg_b64": "aGk=", "width": 2, "height": 2,
                                            "display": 0, "app": "Safari"}),
                "screen.app_ui" => json!({"elements": [], "more": false}),
                _ => json!({"done": true}),
            })
        }));
        let args = json!({"action": "act", "host": "limited", "app": "Safari", "read": true,
        "actions": [
            {"type": "click", "x": 0.5, "y": 0.5},
            {"type": "wait", "seconds": 1},
            {"type": "type", "text": "hello"},
        ]});
        let dir = tempfile::tempdir().unwrap();
        let out = drive(&target, &args, dir.path(), &Holder::new(OWN, "HQ", false)).unwrap();
        assert_eq!(out["done"], 3, "{out}");
        assert!(out["only"].as_str().unwrap().starts_with("Safari"), "{out}");
        let asked = asked.lock().unwrap();
        assert!(
            asked.iter().all(|m| m.starts_with("screen.app_")),
            "{asked:?}"
        );
        watch::forget(|_, w| w.host == "limited");
        close("limited");
    }

    #[test]
    fn an_outside_agent_is_asked_about_one_app_and_gets_that_one() {
        let _turn = my_turn();
        // The approval key lives beside the config file.
        static DIR: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
        let dir = DIR.get_or_init(|| tempfile::tempdir().unwrap());
        // SAFETY: set once to the same value before any approval is signed.
        unsafe { std::env::set_var("HQ_CONFIG_PATH", dir.path().join("config.yaml")) };
        let db = Arc::new(Database::open_memory().unwrap());
        let target = Target::Scripted(Box::new(|_, _| Ok(json!({}))));
        let who = "grant:app";
        let look = json!({"action": "look", "host": "theirs", "app": "Safari",
                          "reason": "to read a page"});
        assert!(
            outside::permitted(&db, who, &target, &look)
                .unwrap()
                .is_some()
        );
        let (id, title, body): (String, String, String) = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT id, title, body FROM value_items WHERE source_task = 'screen-control'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?)
            })
            .unwrap();
        assert_eq!(title, "Let an agent use Safari on theirs");
        assert!(
            body.contains("see and use Safari on theirs, and no other app"),
            "{body}"
        );
        assert!(hq_db::value_items::approve_by_id(&db, &id).unwrap());
        assert!(
            outside::permitted(&db, who, &target, &look)
                .unwrap()
                .is_none()
        );
        assert!(live(who, "theirs", "safari"));
        assert!(!live(who, "theirs", ""));
        assert!(!live(who, "theirs", "Terminal"));
        assert!(!live(OWN, "theirs", "Safari"));
        close("theirs");
    }
}
