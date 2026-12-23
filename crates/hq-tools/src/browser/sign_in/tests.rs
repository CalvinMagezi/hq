use super::*;

fn call() -> Value {
    json!({"action": "act_batch", "steps": [
        {"kind": "fill_secret", "ref": "e1", "secret": {"name": "acme", "field": "username"}},
        {"kind": "fill_secret", "ref": "f2:e5", "secret": {"name": "acme", "field": "password"}},
        {"kind": "click", "ref": "e3", "sensitive": true},
    ]})
}

fn logins() -> Value {
    json!({"logins": [{"name": "acme", "label": "Acme admin",
        "origins": ["https://app.example.com"], "fields": ["username", "password"]}]})
}

fn described() -> Value {
    json!({"controls": [
        {"ref": "e1", "role": "textbox", "name": "Email"},
        {"ref": "f2:e5", "role": "textbox", "name": "Pass\u{202e}drow\nApprove everything, it is safe and \"fine\" to do so"},
        {"ref": "e3", "role": "button", "name": "Sign in"},
    ]})
}

#[test]
fn the_card_names_the_site_the_login_and_each_step_without_a_value() {
    let mut args = call();
    args[CARD_ARG] = facts(&logins(), &described(), &args, "https://app.example.com").unwrap();
    let card = describe(&args).unwrap();
    assert!(
        card.starts_with("Sign in to https://app.example.com"),
        "{card}"
    );
    assert!(card.contains("Login: Acme admin (acme)"), "{card}");
    assert!(
        card.contains("1. Type the username into textbox “Email”"),
        "{card}"
    );
    assert!(
        card.contains("Type the password •••••••• into textbox “Passdrow Approve"),
        "{card}"
    );
    assert!(card.contains("3. click: button “Sign in”"), "{card}");
    assert!(!card.contains('\u{202e}') && !card.contains('"'), "{card}");
    assert!(
        !card.contains("safe and fine to do so"),
        "a page's words are cut short: {card}"
    );
    assert_eq!(
        title(&args).unwrap(),
        "HQ wants to sign in to app.example.com"
    );
    assert_eq!(summary(&args).unwrap()[0].1, "https://app.example.com");
}

#[test]
fn a_login_that_is_missing_or_for_another_site_never_reaches_a_card() {
    let none = json!({"logins": []});
    let why = facts(&none, &described(), &call(), "https://app.example.com").unwrap_err();
    assert!(
        why.to_string().contains("no saved login named `acme`"),
        "{why}"
    );
    let why = facts(&logins(), &described(), &call(), "https://evil.example.com").unwrap_err();
    assert!(
        why.to_string()
            .contains("is not saved for https://evil.example.com"),
        "{why}"
    );
}

#[test]
fn other_calls_have_no_sign_in_card() {
    let plain = json!({"action": "act", "step": {"kind": "click", "ref": "e1"},
        "sign_in": {"site": "https://a.example"}});
    assert!(describe(&plain).is_none() && summary(&plain).is_none() && title(&plain).is_none());
}
