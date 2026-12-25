use serde_json::json;

use super::*;
use crate::agent_host::NativeBackend;
use crate::browser::{needs_owner_card, needs_signed_yes};
use crate::lockbox::test_logins::{self, PASSWORD};

fn call(name: &str, last: Value) -> Value {
    json!({"action": "act_batch", "steps": [
        {"kind": "fill_secret", "ref": "e1", "secret": {"name": name, "field": "username"}},
        {"kind": "fill_secret", "ref": "e2", "secret": {"name": name, "field": "password"}},
        last,
    ]})
}

#[test]
fn one_yes_covers_a_login_until_it_ends_and_no_other() {
    test_logins::install();

    // What the model hears: names and sites, never whose; a login that is off only when asked by site.
    let names = |site: &str| -> Vec<String> {
        logins::list(site)
            .iter()
            .map(|l| l["name"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(names(""), ["news", "shop", "staging"]);
    assert_eq!(names("https://old.example.com/login"), ["old"]);
    assert!(!json!(logins::list("")).to_string().contains("sam@"));

    let click = json!({"kind": "click", "ref": "e3"});
    let shop = call("shop", click.clone());
    assert!(needs_owner_card(&shop));
    opened(&shop);
    // No card now, and the computer still gets a signed yes.
    assert!(!needs_owner_card(&shop) && needs_signed_yes(&shop));
    // Another login, a password that confirms something, and an upload still ask.
    assert!(needs_owner_card(&call("news", click.clone())));
    let confirms = call(
        "shop",
        json!({"kind": "click", "ref": "e3", "sensitive": true}),
    );
    assert!(needs_owner_card(&confirms) && !one_yes_covers(&confirms));
    let upload = json!({"kind": "upload", "ref": "e4", "files": ["/tmp/x"]});
    assert!(needs_owner_card(&call("shop", upload)));

    let here: Host = std::sync::Arc::new(NativeBackend::new("/nowhere"));
    let lent = lend(&here, &shop, "https://shop.example.com").unwrap();
    assert_eq!(lent["shop"]["password"], PASSWORD);
    let e = lend(&here, &shop, "https://shop.example.org").unwrap_err();
    assert!(e.to_string().contains("may not be sent"), "{e}");
    let e = lend(
        &here,
        &call("old", click.clone()),
        "https://old.example.com",
    )
    .unwrap_err();
    assert!(e.to_string().contains("switched off"), "{e}");
    // One that only that computer has is left to it.
    let own = call("theirs", click);
    assert!(
        lend(&here, &own, "https://x.example.com")
            .unwrap()
            .is_empty()
            && !all_here(&own)
    );
    opened(&own);
    assert!(needs_owner_card(&own));

    close_all();
    assert!(needs_owner_card(&shop));
}
