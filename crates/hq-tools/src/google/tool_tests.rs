use super::*;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hq_lockbox::{FileKey, Kind, NewItem, Secret, SendAs};
use std::sync::Arc;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const TOKEN: &str = "planted-pass-0123456789";

pub(super) struct Rig {
    _tmp: tempfile::TempDir,
    pub lockbox: Lockbox,
    pub tool: GoogleTool,
    pub server: MockServer,
    pub service: methods::Service,
}

/// `name` is the item: passes are kept per process, so each test has its own.
pub(super) async fn rig(name: &str, scopes: &str) -> Rig {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    std::fs::create_dir_all(vault.join("Files")).unwrap();
    std::fs::write(vault.join("Files/plan.pdf"), b"%PDF-planted").unwrap();
    let server = MockServer::start().await;
    let lockbox = Lockbox::new(
        tmp.path().join("lockbox"),
        Arc::new(FileKey(tmp.path().join("key"))),
    );
    let item = NewItem {
        name: name.into(),
        label: "Google, owner@example.com".into(),
        kind: Kind::SignIn,
        origins: vec!["oauth2.googleapis.com".into(), server.uri()],
        send_as: SendAs::Bearer,
        on: true,
    };
    let secret = Secret::new()
        .with("client_id", "x".to_string())
        .and_then(|s| s.with("client_secret", "x".to_string()))
        .and_then(|s| s.with("refresh_token", "x".to_string()))
        .and_then(|s| s.with("scopes", scopes.to_string()))
        .unwrap();
    lockbox.put(&item, &secret, false).unwrap();
    sign_in::seed_pass(name, lockbox.meta(name).unwrap().updated_at, TOKEN);
    let service = methods::Service::read("drive", &methods::sample(&server.uri())).unwrap();
    Rig {
        tool: GoogleTool::new(vault, Door::Chat),
        _tmp: tmp,
        lockbox,
        server,
        service,
    }
}

impl Rig {
    async fn run(&self, args: Value, asked: bool) -> Result<Value> {
        let call = Call::parse(&args)?;
        self.tool
            .run_with(
                &self.lockbox,
                &call,
                &args,
                asked,
                &self.service,
                &self.server.uri(),
            )
            .await
    }
    pub async fn answers(&self, verb: &str, at: &str, times: u64, with: ResponseTemplate) {
        Mock::given(method(verb))
            .and(path(at))
            .and(header("Authorization", format!("Bearer {TOKEN}").as_str()))
            .respond_with(with)
            .expect(times)
            .mount(&self.server)
            .await;
    }
}

pub(super) fn ok(body: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(body)
}

pub(super) const NARROW: &str = "https://www.googleapis.com/auth/drive.file";

#[tokio::test]
async fn looking_uses_the_pass_and_never_shows_it() {
    let r = rig("look", NARROW).await;
    r.answers(
        "GET",
        "/drive/v3/files",
        1,
        ok(json!({"files": [{"id": "f1", "name": TOKEN}]})),
    )
    .await;
    let out = r
        .run(json!({"method": "drive.files.list"}), false)
        .await
        .unwrap();
    assert_eq!(out["files"][0]["name"], "[REDACTED]");
    let last = &r.lockbox.uses(1)[0];
    assert_eq!(
        (last.item.as_str(), last.what.as_str()),
        ("look", "drive.files.list")
    );
}

#[tokio::test]
async fn a_new_file_in_a_private_folder_is_saved_unasked() {
    let r = rig("save", NARROW).await;
    r.answers(
        "GET",
        "/drive/v3/files/mine",
        1,
        ok(json!({"name": "Mine", "shared": false})),
    )
    .await;
    r.answers(
        "POST",
        "/upload/drive/v3/files",
        1,
        ok(json!({"id": "new"})),
    )
    .await;
    let args = json!({"method": "drive.files.create", "file": "Files/plan.pdf",
        "body": {"parents": ["mine"]}});
    assert!(!needs_owner(&args));
    assert_eq!(r.run(args, false).await.unwrap()["id"], "new");
    let sent = r.server.received_requests().await.unwrap();
    let body = String::from_utf8_lossy(&sent.last().unwrap().body).into_owned();
    assert!(
        body.contains("\"name\":\"plan.pdf\"") && body.contains("%PDF-planted"),
        "{body}"
    );
    assert!(body.contains("Content-Type: application/pdf"));
}

/// A folder somebody else can open, one on a shared drive, and one Google says nothing about.
#[tokio::test]
async fn a_place_others_can_open_stops_an_unasked_save() {
    for (n, folder) in [
        json!({"name": "Team", "shared": true}),
        json!({"name": "Team", "shared": false, "driveId": "d"}),
        json!({"name": "Team"}),
    ]
    .into_iter()
    .enumerate()
    {
        let r = rig(&format!("shared{n}"), NARROW).await;
        r.answers("GET", "/drive/v3/files/team", 1, ok(folder))
            .await;
        r.answers("POST", "/drive/v3/files", 0, ok(json!({}))).await;
        let args = json!({"method": "drive.files.create", "body": {"parents": ["team"]}});
        let e = r.run(args, false).await.unwrap_err().to_string();
        assert!(e.contains("shared_place") && e.contains("Team"), "{e}");
    }
    // Said to be shared, the same call waits for the owner, and then runs.
    let args = json!({"method": "drive.files.create", "body": {"parents": ["team"]}, "shared_place": true});
    assert!(needs_owner(&args));
    let r = rig("said", NARROW).await;
    r.answers("POST", "/drive/v3/files", 1, ok(json!({"id": "n"})))
        .await;
    r.run(args, true).await.unwrap();
}

#[tokio::test]
async fn an_edit_with_a_wide_sign_in_waits_for_the_owner() {
    let r = rig("wide", "https://www.googleapis.com/auth/drive").await;
    let args =
        json!({"method": "drive.files.update", "params": {"fileId": "f"}, "body": {"name": "x"}});
    assert!(!needs_owner(&args));
    let e = r.run(args, false).await.unwrap_err().to_string();
    assert!(e.contains("every file"), "{e}");
    assert!(r.server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_download_is_kept_beside_what_is_there() {
    let r = rig("down", NARROW).await;
    r.answers(
        "GET",
        "/drive/v3/files/f",
        1,
        ResponseTemplate::new(200).set_body_bytes(b"\xff\xfe"),
    )
    .await;
    let args = json!({"method": "drive.files.get", "params": {"fileId": "f", "alt": "media"},
        "save_as": "plan.pdf"});
    let out = r.run(args, false).await.unwrap();
    assert_eq!(out, json!({"saved": "Files/plan 2.pdf", "bytes": 2}));
    for bad in [
        "../x.pdf",
        "/etc/x.pdf",
        "_system/x.pdf",
        ".hid/x.pdf",
        "Notes/x.md",
        "x",
        "x.sh",
    ] {
        let args = json!({"method": "drive.files.get", "params": {"fileId": "f"}, "save_as": bad});
        assert!(r.run(args, false).await.is_err(), "{bad}");
    }
}

#[tokio::test]
async fn a_refusal_says_what_the_owner_can_do() {
    let r = rig("refuse", NARROW).await;
    let said = json!({"error": {"message": "Request had insufficient authentication scopes."}});
    r.answers(
        "GET",
        "/drive/v3/files",
        1,
        ResponseTemplate::new(403).set_body_json(said),
    )
    .await;
    let e = r
        .run(json!({"method": "drive.files.list"}), false)
        .await
        .unwrap_err();
    assert!(e.to_string().contains("Read and save"), "{e}");
}

#[test]
fn what_runs_unasked_and_what_waits() {
    let free = |v: Value| assert!(!needs_owner(&v), "{v}");
    let asks = |v: Value| assert!(needs_owner(&v), "{v}");
    let m = |method: &str, params: Value, body: Value| json!({"method": method, "params": params, "body": body});
    let look = |method: &str| json!({"method": method});

    free(look("drive.files.list"));
    free(look("gmail.users.messages.get"));
    free(look("sheets.spreadsheets.values.batchGet"));
    free(m(
        "calendar.freebusy.query",
        json!({}),
        json!({"items": []}),
    ));
    free(m(
        "gmail.users.drafts.create",
        json!({"userId": "me"}),
        json!({"message": {"raw": "a"}}),
    ));
    free(m(
        "tasks.tasks.insert",
        json!({"tasklist": "@default"}),
        json!({"title": "x"}),
    ));
    free(m(
        "calendar.events.insert",
        json!({"calendarId": "primary"}),
        json!({"summary": "x"}),
    ));
    free(m(
        "docs.documents.batchUpdate",
        json!({"documentId": "d"}),
        json!({"requests": [{"insertText": {}}]}),
    ));
    free(m(
        "sheets.spreadsheets.values.append",
        json!({"spreadsheetId": "s", "range": "A1", "valueInputOption": "RAW"}),
        json!({"values": []}),
    ));
    free(json!({"method": "drive.permissions.create", "help": true}));

    for method in [
        "gmail.users.messages.send",
        "gmail.users.messages.trash",
        "drive.files.delete",
        "drive.files.emptyTrash",
        "drive.files.copy",
        "drive.files.watch",
        "drive.permissions.create",
        "calendar.events.delete",
        "gmail.users.settings.filters.create",
        "people.people.createContact",
        "script.scripts.run",
        "drive",
        "",
        "drive.files.list?x",
        "drive..list",
    ] {
        asks(look(method));
    }
    // The same methods with something in them that reaches others or goes elsewhere.
    asks(m(
        "calendar.events.insert",
        json!({"calendarId": "primary"}),
        json!({"summary": "x", "attendees": [{"email": "a@example.com"}]}),
    ));
    asks(m(
        "calendar.events.insert",
        json!({"calendarId": "team@example.com"}),
        json!({}),
    ));
    asks(m(
        "calendar.events.insert",
        json!({"calendarId": "primary", "sendUpdates": "all"}),
        json!({}),
    ));
    asks(m(
        "gmail.users.drafts.create",
        json!({"userId": "boss@example.com"}),
        json!({}),
    ));
    asks(m(
        "drive.files.update",
        json!({"fileId": "f", "addParents": "p"}),
        json!({}),
    ));
    asks(m(
        "drive.files.update",
        json!({"fileId": "f"}),
        json!({"trashed": true}),
    ));
    asks(m(
        "docs.documents.batchUpdate",
        json!({"documentId": "d"}),
        json!({"requests": [{"insertText": {}}, {"insertInlineImage": {"uri": "https://example.com"}}]}),
    ));
    asks(m(
        "sheets.spreadsheets.values.update",
        json!({"spreadsheetId": "s", "range": "A1", "valueInputOption": "USER_ENTERED"}),
        json!({}),
    ));
    asks(m(
        "sheets.spreadsheets.batchUpdate",
        json!({"spreadsheetId": "s"}),
        json!({"requests": [{"updateCells": {}}]}),
    ));
    asks(
        json!({"method": "drive.files.create", "file": "Files/page.html",
        "body": {"mimeType": "application/vnd.google-apps.document"}}),
    );
    asks(json!({"method": "drive.files.list", "body": {"x": 1}}));
}

/// A look that Google does not serve as a read never runs.
#[tokio::test]
async fn a_look_is_checked_against_googles_own_word() {
    let mut r = rig("verb", NARROW).await;
    let mut doc = methods::sample(&r.server.uri());
    doc["resources"]["files"]["methods"]["list"]["httpMethod"] = json!("POST");
    r.service = methods::Service::read("drive", &doc).unwrap();
    let e = r
        .run(json!({"method": "drive.files.list"}), false)
        .await
        .unwrap_err();
    assert!(e.to_string().contains("changes something"), "{e}");
}

#[test]
fn mail_is_written_as_text_and_shown_as_text() {
    let raw = "To: a@example.com\nSubject: Caf\u{e9}\nX-Long: x\nBcc: b@example.com,\n c@example.com\n\nHello";
    let mut body = json!({"message": {"raw": raw}});
    let shown = reply::outgoing_mail(&body).unwrap();
    let first = shown.split("\n\n").next().unwrap();
    assert_eq!(
        first,
        "Goes to\nTo: a@example.com\nBcc: b@example.com, c@example.com"
    );
    reply::seal_mail(&mut body);
    let sealed = body["message"]["raw"].as_str().unwrap().to_string();
    let sent = String::from_utf8(URL_SAFE_NO_PAD.decode(&sealed).unwrap()).unwrap();
    assert!(sent.contains("Subject: =?UTF-8?B?Q2Fmw6k=?=\r\n"), "{sent}");
    assert!(sent.contains("charset=UTF-8") && sent.ends_with("\r\n\r\nHello"));
    // Already sealed stays as it is, and is still read out on the card.
    reply::seal_mail(&mut body);
    assert_eq!(body["message"]["raw"], sealed);
    assert!(
        reply::outgoing_mail(&body)
            .unwrap()
            .contains("Bcc: b@example.com, c@example.com")
    );
    // A draft is not sent blind.
    assert!(
        Call::parse(&json!({"method": "gmail.users.drafts.send", "body": {"id": "r1"}})).is_err()
    );
}

#[test]
fn mail_that_came_in_reads_as_text() {
    let e = |t: &str| URL_SAFE_NO_PAD.encode(t);
    let mut v = json!({"payload": {"mimeType": "multipart/alternative", "parts": [
        {"mimeType": "text/plain", "body": {"data": e("Hello"), "size": 5}},
        {"mimeType": "text/html", "body": {"data": e("<p>Hello</p>")}},
        {"mimeType": "image/png", "body": {"data": e("png")}},
    ]}});
    reply::open_mail(&mut v);
    let parts = v["payload"]["parts"].as_array().unwrap();
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0]["body"], json!({"text": "Hello", "size": 5}));
    assert_eq!(parts[1]["body"], json!({}));
}

#[test]
fn a_card_names_the_file_google_named() {
    reply::remember_names(&json!({"files": [{"id": "id-of-budget", "name": "Budget"}]}));
    let card = describe(&json!({"method": "drive.permissions.create",
        "params": {"fileId": "id-of-budget"}, "body": {"role": "reader", "emailAddress": "a@example.com"}}))
    .unwrap();
    assert!(card.contains("share a file"), "{card}");
    assert!(card.contains("fileId: id-of-budget (Budget)"), "{card}");
    assert!(card.contains("a@example.com"));
}

/// Two accounts, and a caller the owner let use only one: it never hears whose the other is, and still has
/// to name the one it means, so the owner's card says so.
#[tokio::test]
async fn a_caller_hears_only_of_the_accounts_it_was_given() {
    let mut r = rig("mine", "x").await;
    let other = NewItem {
        name: "other".into(),
        label: "Google, private@example.com".into(),
        kind: Kind::SignIn,
        origins: vec!["oauth2.googleapis.com".into()],
        send_as: SendAs::Bearer,
        on: true,
    };
    let secret = Secret::new().with("client_id", "x".to_string()).unwrap();
    r.lockbox.put(&other, &secret, false).unwrap();
    let db = Arc::new(hq_db::Database::open_memory().unwrap());
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO mcp_oauth_grants
                 (id, client_id, client_name, label, grant_scope, scope, resource, created_at, expires_at)
             VALUES ('g1', 'c', 'c', 'Claude', 'full', 's', 'r', 1, 1)",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let actor = hq_db::actors::grant("g1");
    let who = door::caller(&db, Some(&actor)).unwrap();
    r.lockbox
        .allow(who.clone(), "mine", Access::Read, None)
        .unwrap();
    r.lockbox.allow(who, "other", Access::Off, None).unwrap();
    r.tool = GoogleTool::new(r.tool.vault.clone(), Door::Mcp(db.clone()));

    let look = |account: &str| json!({"method": "drive.files.list", "account": account, hq_db::actors::ACTOR_ARG: actor});
    let unnamed = r.run(look(""), false).await.unwrap_err().to_string();
    assert!(unnamed.contains("mine ("), "{unnamed}");
    for (account, said) in [("", unnamed.as_str()), ("other", "no Google sign-in")] {
        let e = r.run(look(account), false).await.unwrap_err().to_string();
        assert!(e.contains(said), "{e}");
        assert!(!e.contains("private@"), "{e}");
    }
    let theirs = Theirs::of(&r.tool.door, &r.lockbox, &look("")).unwrap();
    let told = sign_in::accounts(&r.lockbox, |n| theirs.may(n).is_some());
    assert_eq!(told.len(), 1);

    r.answers("GET", "/drive/v3/files", 1, ok(json!({"files": []})))
        .await;
    r.run(look("mine"), false).await.unwrap();
}
