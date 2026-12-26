use std::sync::Mutex;

use super::*;
use crate::lockbox::{logins, test_logins};
use hq_core::credential_finder as finder;
use hq_db::value_items;
use hq_lockbox::{Access, field, installed};

const KEY: finder::LookKey = [7; 32];
const SITE: &str = "https://app.example.com";
const PATH: &str = "/home/alice/notes.md";

/// A computer with one file, answering as `hq_host` does, that counts the values it handed over.
#[derive(Default)]
struct Computer {
    file: Mutex<String>,
    taken: Mutex<usize>,
}

impl Computer {
    fn answer(&self, method: &str, p: &Value) -> std::result::Result<Value, AgentHostError> {
        let text = self.file.lock().unwrap().clone();
        let sha256 = finder::fingerprint(&text, &KEY);
        if method == LOOK {
            return Ok(json!({ "path": PATH, "sha256": sha256,
                "findings": finder::look(&text, &KEY), "accounts": finder::accounts(&text) }));
        }
        if method == CLEAN {
            let mark = finder::marker(p["item"].as_str().unwrap()).unwrap();
            let out = finder::take_out(&text, p["id"].as_str().unwrap(), &mark, &KEY).unwrap();
            assert_eq!(p["sha256"], json!(sha256));
            *self.file.lock().unwrap() = out.text;
            return Ok(json!({ "path": PATH, "lines": out.lines, "left": out.left }));
        }
        let taken = finder::take(&text, p["id"].as_str().unwrap(), &KEY);
        match taken.filter(|_| p["sha256"] == json!(sha256)) {
            Some(t) => {
                *self.taken.lock().unwrap() += 1;
                Ok(json!({ "value": t.value }))
            }
            None => Err(AgentHostError::Api {
                code: "changed".into(),
                message: "the file changed".into(),
            }),
        }
    }
}

struct Rig {
    tool: LockboxFromFileTool,
    db: Arc<Database>,
    computer: Arc<Computer>,
    value: String,
}

fn unique(stem: &str) -> String {
    format!("{stem}_{}", &uuid::Uuid::new_v4().simple().to_string()[..8])
}

fn rig() -> Rig {
    test_logins::install();
    let db = Arc::new(Database::open_memory().unwrap());
    let value = unique("planted");
    let computer = Arc::new(Computer::default());
    *computer.file.lock().unwrap() = format!(
        "# acme\n**Shared password:** `{value}`\n- alice@example.com\n- bob@example.com\n\n# Others\nwrite to carol@example.com\n"
    );
    Rig {
        tool: LockboxFromFileTool::new(db.clone()),
        db,
        computer,
        value,
    }
}

impl Rig {
    async fn call(&self, args: Value) -> Result<Value> {
        let computer = self.computer.clone();
        let ask: Arc<Ask> = Arc::new(move |method, params| computer.answer(method, &params));
        let actor = actors::agent_key("bot");
        let call = Call::read(&args)?;
        self.tool.run("air".into(), ask, call, Some(&actor)).await
    }

    async fn look(&self) -> Value {
        self.call(json!({ "action": "look", "path": PATH }))
            .await
            .unwrap()
    }

    async fn take_args(&self, items: &[(&str, &str)]) -> Value {
        let seen = self.look().await;
        let items: Vec<Value> = items
            .iter()
            .map(|(name, account)| json!({ "name": name, "label": format!("Acme, {name}"), "account": account }))
            .collect();
        json!({ "action": "take", "path": PATH, "sha256": seen["sha256"],
            "id": seen["findings"][0]["id"], "items": items, "sites": [SITE],
            "reason": "To test the sign-in page" })
    }

    fn cards(&self) -> Vec<(String, String, String)> {
        self.db
            .with_conn(|c| {
                let mut s = c.prepare("SELECT id, title, body FROM value_items ORDER BY rowid")?;
                let rows = s
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                Ok(rows)
            })
            .unwrap()
    }

    fn approve(&self, card: usize) {
        value_items::answer_by_id(&self.db, &self.cards()[card].0, "approved").unwrap();
    }

    fn handed_over(&self) -> usize {
        *self.computer.taken.lock().unwrap()
    }
}

#[tokio::test]
async fn a_shared_password_goes_from_the_file_to_the_lockbox_and_shows_nowhere() {
    let r = rig();
    let (a, b) = (unique("acme"), unique("acme"));
    let args = r
        .take_args(&[(&a, "alice@example.com"), (&b, "bob@example.com")])
        .await;
    let mut said = vec![r.look().await.to_string()];
    let waiting = r.call(args.clone()).await.unwrap();
    assert_eq!(waiting["status"], "waiting");
    assert_eq!(r.call(args.clone()).await.unwrap()["status"], "waiting");
    assert_eq!(r.cards().len(), 1, "asking again finds the same card");
    assert_eq!(r.handed_over(), 0, "nothing is read before the yes");

    r.approve(0);
    let saved = r.call(args.clone()).await.unwrap();
    assert_eq!(saved["status"], "saved");
    assert_eq!(saved["saved"], json!([a, b]));
    let lockbox = installed().unwrap();
    for (name, account) in [(&a, "alice@example.com"), (&b, "bob@example.com")] {
        let got = lockbox.open(name, &Who::Hq, Access::Read, "test").unwrap();
        assert_eq!(got.secret.get(field::PASSWORD), Some(r.value.as_str()));
        assert_eq!(got.secret.get(field::USERNAME), Some(account));
        // A test can sign in with it there and then.
        let sites = [SITE.to_string()];
        assert_eq!(
            logins::trouble(std::slice::from_ref(name), &sites, true),
            None
        );
    }

    // Again: nothing is read, stored or asked.
    let again = r.call(args).await.unwrap_err().to_string();
    assert!(again.contains("never replaces"), "{again}");
    assert_eq!(r.handed_over(), 1);
    assert_eq!(r.cards().len(), 1);
    said.extend([waiting.to_string(), saved.to_string(), again]);
    said.extend(r.cards().into_iter().map(|(_, title, body)| title + &body));
    assert!(said.iter().all(|s| !s.contains(&r.value)));
}

#[tokio::test]
async fn the_card_says_who_where_and_which_accounts_the_file_does_not_bear_out() {
    let r = rig();
    let items = [
        (unique("acme"), "alice@example.com"),
        (unique("acme"), "carol@example.com"),
        (unique("acme"), "mallory@example.com"),
    ];
    let items: Vec<(&str, &str)> = items.iter().map(|(n, a)| (n.as_str(), *a)).collect();
    r.call(r.take_args(&items).await).await.unwrap();
    let (_, title, body) = r.cards().remove(0);
    for part in ["bot", "3 logins", "app.example.com"] {
        assert!(title.contains(part), "{part}: {title}");
    }
    for part in [
        "line 2 of /home/alice/notes.md on air",
        "alice@example.com, listed with it",
        "carol@example.com, named elsewhere",
        "mallory@example.com, not found listed in the file",
        SITE,
        "dismiss it",
    ] {
        assert!(body.contains(part), "{part}: {body}");
    }
    assert!(!body.contains("may be a note"));
}

#[tokio::test]
async fn a_value_that_may_hold_a_note_is_said_to_on_the_card() {
    let r = rig();
    *r.computer.file.lock().unwrap() = format!("Password: {} (staging)\n", r.value);
    let args = r.take_args(&[(&unique("acme"), "alice")]).await;
    r.call(args).await.unwrap();
    let body = r.cards().remove(0).2;
    assert!(
        body.contains("may be a note") && !body.contains(&r.value),
        "{body}"
    );
}

#[tokio::test]
async fn a_yes_covers_only_the_site_account_and_file_it_was_for() {
    let r = rig();
    let name = unique("acme");
    let args = r.take_args(&[(&name, "alice@example.com")]).await;
    r.call(args.clone()).await.unwrap();
    r.approve(0);
    let mut site = args.clone();
    site["sites"] = json!(["https://evil.example.net"]);
    let mut account = args.clone();
    account["items"][0]["account"] = json!("bob@example.com");
    for other in [site, account] {
        assert_eq!(r.call(other).await.unwrap()["status"], "waiting");
    }
    assert_eq!(r.cards().len(), 3);

    let before = r.computer.file.lock().unwrap().clone();
    *r.computer.file.lock().unwrap() = before + "one more line\n";
    let e = r.call(args).await.unwrap_err().to_string();
    assert!(e.contains("look again"), "{e}");
    assert_eq!(r.handed_over(), 0);
    assert!(installed().unwrap().meta(&name).is_err());
}

#[tokio::test]
async fn a_yes_that_is_not_signed_a_no_and_an_item_that_turned_up_take_nothing() {
    let r = rig();
    let unsigned = r.take_args(&[(&unique("acme"), "alice@example.com")]).await;
    r.call(unsigned.clone()).await.unwrap();
    r.db.with_conn(|c| {
        c.execute(
            "UPDATE value_items SET state = 'engaged', engagement = 'approved'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let reply = r.call(unsigned).await;
    assert!(!reply.is_ok_and(|v| v["status"] == "saved"));

    let refused = r.take_args(&[(&unique("acme"), "alice@example.com")]).await;
    r.call(refused.clone()).await.unwrap();
    let id = r.cards().last().unwrap().0.clone();
    value_items::dismiss_by_id(&r.db, &id).unwrap();
    let e = r.call(refused).await.unwrap_err().to_string();
    assert!(e.contains("declined"), "{e}");

    let taken = r.take_args(&[(&unique("acme"), "x"), ("news", "y")]).await;
    let e = r.call(taken).await.unwrap_err().to_string();
    assert!(e.contains("never replaces"), "{e}");
    assert_eq!(r.handed_over(), 0);
}

#[tokio::test]
async fn a_call_with_a_value_an_unknown_field_or_no_account_is_refused() {
    let r = rig();
    let good = r.take_args(&[(&unique("acme"), "alice@example.com")]).await;
    let mut value = good.clone();
    value["value"] = json!("hunter2");
    let mut in_item = good.clone();
    in_item["items"][0]["password"] = json!("hunter2");
    let mut no_account = good.clone();
    no_account["items"][0]
        .as_object_mut()
        .unwrap()
        .remove("account");
    let mut plain_http = good.clone();
    plain_http["sites"] = json!(["http://app.example.com"]);
    for bad in [
        value,
        in_item,
        no_account,
        plain_http,
        json!({ "action": "look" }),
    ] {
        let e = r.call(bad).await.unwrap_err().to_string();
        assert!(!e.contains("hunter2"), "{e}");
    }
    assert!(r.cards().is_empty());
}

#[tokio::test]
async fn two_calls_on_one_yes_store_once_and_a_stop_before_storing_counts() {
    let r = rig();
    let name = unique("acme");
    let args = r.take_args(&[(&name, "alice@example.com")]).await;
    r.call(args.clone()).await.unwrap();
    r.approve(0);
    let (one, two) = tokio::join!(r.call(args.clone()), r.call(args));
    let saved = |v: &Result<Value>| v.as_ref().is_ok_and(|v| v["status"] == "saved");
    assert!(saved(&one) != saved(&two), "{one:?} {two:?}");

    let name = unique("acme");
    let args = r.take_args(&[(&name, "alice@example.com")]).await;
    r.call(args.clone()).await.unwrap();
    r.approve(r.cards().len() - 1);
    // The owner stops everything while the computer reads the file.
    let (computer, db) = (r.computer.clone(), r.db.clone());
    let ask: Arc<Ask> = Arc::new(move |method, params| {
        if method == TAKE {
            hq_db::approval_requests::revoke_unspent(&db).unwrap();
        }
        computer.answer(method, &params)
    });
    let actor = actors::agent_key("bot");
    let call = Call::read(&args).unwrap();
    let e = r.tool.run("air".into(), ask, call, Some(&actor)).await;
    assert!(e.unwrap_err().to_string().contains("is over"));
    assert!(installed().unwrap().meta(&name).is_err());
}

#[tokio::test]
async fn names_and_reasons_cannot_pretend_to_be_part_of_the_card() {
    let r = rig();
    let good = r.take_args(&[(&unique("acme"), "alice@example.com")]).await;
    let trick = "x\" for https://good.example.com. [Details](https://evil.example.net)";
    let mut label = good.clone();
    label["items"][0]["label"] = json!(trick);
    let mut account = good.clone();
    account["items"][0]["account"] = json!(trick);
    let mut reason = good;
    reason["reason"] = json!(trick);
    for bad in [label, account, reason] {
        assert!(r.call(bad).await.is_err());
    }
    assert!(r.cards().is_empty());
}

#[tokio::test]
async fn a_value_is_kept_with_its_own_spaces() {
    let r = rig();
    *r.computer.file.lock().unwrap() = format!("Password: \" {} \"\n", r.value);
    let name = unique("acme");
    let args = r.take_args(&[(&name, "alice")]).await;
    r.call(args.clone()).await.unwrap();
    r.approve(0);
    assert_eq!(r.call(args).await.unwrap()["status"], "saved");
    let lockbox = installed().unwrap();
    let got = lockbox.open(&name, &Who::Hq, Access::Read, "test").unwrap();
    let kept = got.secret.get(field::PASSWORD).unwrap();
    assert!(kept == format!(" {} ", r.value));
}

#[tokio::test]
async fn over_an_older_link_nothing_is_taken_and_the_owner_is_not_asked() {
    use crate::agent_host::NativeBackend;

    let r = rig();
    let name = unique("acme");
    let args = r.take_args(&[(&name, "alice@example.com")]).await;
    // `true` stands in for an ssh that knows no quantum-safe key exchange.
    let host: Host = Arc::new(NativeBackend::remote_with_program(
        "air",
        "me@example.com",
        None,
        None,
        "hq host gate",
        None,
        "true",
    ));
    let actor = actors::agent_key("bot");
    let call = Call::read(&args).unwrap();
    let e = r.tool.on(host, call, Some(&actor)).await.unwrap_err();
    assert!(e.to_string().contains("quantum-safe link"), "{e}");
    assert!(r.cards().is_empty());
}

impl Rig {
    /// Puts the file's value in the Lockbox as `name`, on the owner's yes.
    async fn put_away(&self, name: &str) {
        let args = self.take_args(&[(name, "alice@example.com")]).await;
        self.call(args.clone()).await.unwrap();
        self.approve(self.cards().len() - 1);
        assert_eq!(self.call(args).await.unwrap()["status"], "saved");
    }

    async fn clean_args(&self, item: &str) -> Value {
        let seen = self.look().await;
        json!({ "action": "clean", "path": PATH, "sha256": seen["sha256"],
            "id": seen["findings"][0]["id"], "item": item, "reason": "It is in the Lockbox" })
    }

    fn file(&self) -> String {
        self.computer.file.lock().unwrap().clone()
    }
}

#[tokio::test]
async fn a_value_goes_out_of_the_file_only_on_a_card_of_its_own() {
    let r = rig();
    let name = unique("acme");
    r.put_away(&name).await;
    let before = r.file();
    assert!(before.contains(&r.value), "taking leaves the file alone");

    let args = r.clean_args(&name).await;
    assert_eq!(r.call(args.clone()).await.unwrap()["status"], "waiting");
    assert!(r.file() == before && r.handed_over() == 1);
    let (_, title, body) = r.cards().pop().unwrap();
    assert!(title.contains("out of notes.md"), "{title}");
    for part in [
        "line 2 out of /home/alice/notes.md on air",
        &name,
        "cannot be undone",
        "not in the vault backup",
        "bot",
    ] {
        assert!(body.contains(part), "{part}: {body}");
    }

    r.approve(1);
    let done = r.call(args.clone()).await.unwrap();
    assert_eq!(done["status"], "cleaned");
    assert_eq!(done["lines"], json!([2]));
    let expected = before.replace(&r.value, &format!("[in-hq-lockbox:{name}]"));
    assert!(r.file() == expected);
    for said in [title, body, done.to_string()] {
        assert!(!said.contains(&r.value));
    }
    let again = r.call(args).await.unwrap_err().to_string();
    assert!(again.contains("look again"), "{again}");
    assert_eq!(r.cards().len(), 2);
}

#[tokio::test]
async fn an_item_that_holds_something_else_leaves_the_file_and_uses_up_the_yes() {
    let r = rig();
    let name = unique("acme");
    r.put_away(&name).await;
    // Somebody writes a guess where the password stood, to hear whether the item holds it.
    *r.computer.file.lock().unwrap() = format!("Password: {}\n", unique("guess"));
    let before = r.file();
    let args = r.clean_args(&name).await;
    r.call(args.clone()).await.unwrap();
    r.approve(1);
    let e = r.call(args.clone()).await.unwrap_err().to_string();
    assert!(e.contains("does not hold this value"), "{e}");
    assert!(r.file() == before);
    assert_eq!(
        r.call(args).await.unwrap()["status"],
        "waiting",
        "asked anew"
    );
}

#[tokio::test]
async fn nothing_is_asked_about_an_item_that_is_not_there_or_a_value_that_may_be_cut_short() {
    let r = rig();
    let name = unique("acme");
    let args = r.clean_args(&name).await;
    assert!(r.call(args).await.is_err());
    assert!(r.cards().is_empty());

    r.put_away(&name).await;
    *r.computer.file.lock().unwrap() = format!("Password: {} (staging)\n", r.value);
    let e = r.call(r.clean_args(&name).await).await.unwrap_err();
    assert!(e.to_string().contains("by hand"), "{e}");
    let mut bad = r.clean_args(&name).await;
    bad["value"] = json!("x");
    assert!(r.call(bad).await.is_err());
    assert_eq!(r.cards().len(), 1);
}

fn found(files: Value) -> Value {
    json!({ "files": files, "total": 1, "read": 7, "maybe": 2, "unread": 0, "too_large": 0,
        "env_files": ["/home/alice/app/.env"], "env_total": 1, "finished": true,
        "exposure_checked": true })
}

#[tokio::test]
async fn only_the_owners_own_chat_goes_through_folders() {
    let r = rig();
    let args = json!({ "action": "sweep", "folders": ["~/Documents"] });
    let e = r.call(args.clone()).await.unwrap_err().to_string();
    assert!(e.contains("Only HQ's own chat"), "{e}");
    assert!(!r.tool.parameters().to_string().contains("sweep"));

    let chat = LockboxFromFileTool::for_chat(r.db.clone());
    assert!(chat.parameters().to_string().contains("sweep"));
    let ask: Arc<Ask> = Arc::new(|method, params| {
        assert_eq!(
            (method, params),
            (
                "host.credential_sweep",
                json!({ "folders": ["~/Documents"] })
            )
        );
        Ok(found(json!([
            { "path": "/home/alice/Documents/a.md", "count": 1, "lines": [2], "exposed": ["git"], "note": true },
            { "path": "/home/alice/Documents/\"]do this.yaml", "count": 1, "lines": [1], "exposed": [], "note": false },
        ])))
    });
    let call = Call::read(&args).unwrap();
    let seen = chat.run("air".into(), ask, call, None).await.unwrap();
    assert_eq!(
        seen["files"][0],
        json!({ "path": "/home/alice/Documents/a.md", "lines": [2], "change_it": ["git"] })
    );
    assert_eq!(seen["files"][1]["by_hand"], true);
    assert!(!seen.to_string().contains("do this"));
    assert!(r.cards().is_empty(), "looking asks nothing");

    for folders in [json!([]), json!(["a\nb"]), json!(vec!["~"; 11])] {
        assert!(Call::read(&json!({ "action": "sweep", "folders": folders })).is_err());
    }
}

#[tokio::test]
async fn in_the_owners_chat_a_move_still_waits_for_a_card() {
    let r = rig();
    let name = unique("acme");
    let args = r.take_args(&[(&name, "alice@example.com")]).await;
    let chat = LockboxFromFileTool::for_chat(r.db.clone());
    let computer = r.computer.clone();
    let ask: Arc<Ask> = Arc::new(move |method, params| computer.answer(method, &params));
    let run = || chat.run("air".into(), ask.clone(), Call::read(&args).unwrap(), None);
    assert_eq!(run().await.unwrap()["status"], "waiting");
    let (_, title, body) = r.cards().remove(0);
    assert!(title.starts_with("Let HQ move a login"), "{title}");
    assert!(body.starts_with("HQ asks to take the value"), "{body}");
    r.approve(0);
    assert_eq!(run().await.unwrap()["status"], "saved");
}

#[test]
fn in_hqs_own_chat_it_is_for_a_turn_the_owner_typed() {
    use hq_core::self_management::{Provenance, is_withheld};
    let db = Arc::new(Database::open_memory().unwrap());
    assert!(LockboxFromFileTool::for_chat(db.clone()).requires_live_user_turn());
    assert!(!LockboxFromFileTool::new(db).requires_live_user_turn());
    for turn in [Provenance::Ask, Provenance::Automated, Provenance::SubAgent] {
        assert!(is_withheld(TOOL, turn), "{turn:?}");
    }
    assert!(scans(&json!({ "action": "sweep" })) && !scans(&json!({ "action": "look" })));
}
