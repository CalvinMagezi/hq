use super::*;
use hq_lockbox::FileKey;
use std::sync::Arc;

pub(super) fn rig() -> (tempfile::TempDir, Lockbox) {
    let tmp = tempfile::tempdir().unwrap();
    let lockbox = Lockbox::new(
        tmp.path().join("lockbox"),
        Arc::new(FileKey(tmp.path().join("key"))),
    );
    (tmp, lockbox)
}

const ID: &str = "000-planted.apps.googleusercontent.com";

fn client() -> Client {
    Client::from_typed(ID, "planted-fake-secret").unwrap()
}

fn answer(refresh: Option<&str>) -> String {
    let claims = URL_SAFE_NO_PAD.encode(r#"{"email":"owner@example.com"}"#);
    json!({
        "access_token": "planted-pass",
        "refresh_token": refresh,
        "scope": "openid https://www.googleapis.com/auth/drive.file",
        "id_token": format!("h.{claims}.s"),
    })
    .to_string()
}

#[test]
fn the_client_is_read_from_two_fields_or_the_downloaded_file() {
    let file = json!({"installed": {"client_id": ID, "client_secret": "s"}}).to_string();
    let c = Client::from_typed(&file, "").unwrap();
    assert_eq!((c.id.as_str(), c.secret.as_str()), (ID, "s"));
    let web = json!({"web": {"client_id": ID, "client_secret": "s3cret"}}).to_string();
    let Err(e) = Client::from_typed(&web, "") else {
        panic!("a web client was taken")
    };
    assert!(e.to_string().contains("Desktop app"));
    for (id, secret) in [("me@example.com", "s"), (ID, ""), ("{broken s3cret", "")] {
        let Err(e) = Client::from_typed(id, secret) else {
            panic!("{id} was taken")
        };
        assert!(!e.to_string().contains("s3cret"));
    }
}

#[test]
fn the_address_asks_for_the_right_things_and_holds_no_secret() {
    let flows = Flows::default();
    let url = flows
        .begin(client(), DEFAULT_ITEM, Reach::Read, "http://127.0.0.1:1")
        .unwrap();
    let url = Url::parse(&url).unwrap();
    let get = |k: &str| {
        url.query_pairs()
            .find(|(n, _)| n == k)
            .unwrap()
            .1
            .into_owned()
    };
    assert_eq!(url.host_str(), Some("accounts.google.com"));
    assert_eq!(get("redirect_uri"), "http://127.0.0.1:1/google/return");
    assert_eq!(get("code_challenge_method"), "S256");
    assert!(!url.as_str().contains("planted-fake-secret"));
    let scopes = get("scope");
    assert!(scopes.contains("drive.readonly") && !scopes.contains("compose"));
    // Never the scopes that reach every file or delete mail.
    for reach in [Reach::Read, Reach::ReadAndSave] {
        let all = reach.scopes();
        for wide in [
            "auth/drive",
            "mail.google.com",
            "gmail.modify",
            "auth/calendar",
        ] {
            assert!(!all.split(' ').any(|s| s.ends_with(wide)), "{wide}");
        }
    }
}

#[tokio::test]
async fn a_return_nobody_started_or_a_second_one_does_nothing() {
    let (_tmp, lockbox) = rig();
    let flows = Flows::default();
    assert!(flows.finish(&lockbox, "guess", "code").await.is_err());
    let url = flows
        .begin(client(), DEFAULT_ITEM, Reach::Read, "http://127.0.0.1:1")
        .unwrap();
    let url = Url::parse(&url).unwrap();
    let state = url.query_pairs().find(|(n, _)| n == "state").unwrap().1;
    // The owner pressed Cancel at Google: the state is used up.
    let back = format!("http://127.0.0.1:1/google/return?error=access_denied&state={state}");
    let e = flows.finish_pasted(&lockbox, &back).await.unwrap_err();
    assert!(e.to_string().contains("did not let HQ in"), "{e}");
    let e = flows.finish_pasted(&lockbox, &back).await.unwrap_err();
    assert!(e.to_string().contains("not started here"), "{e}");
    assert!(flows.finish_pasted(&lockbox, "hello").await.is_err());
    assert!(lockbox.list().is_empty());
}

#[tokio::test]
async fn what_google_gives_becomes_one_item() {
    let (_tmp, lockbox) = rig();
    let pending = |item: &str| Pending {
        client: client(),
        item: item.into(),
        verifier: Zeroizing::new("v".into()),
        redirect: String::new(),
        born: Instant::now(),
    };
    assert!(keep(&lockbox, &pending("mine"), &answer(None)).is_err());
    let who = keep(&lockbox, &pending("mine"), &answer(Some("planted-refresh"))).unwrap();
    assert_eq!(who, "owner@example.com");
    let meta = lockbox.meta("mine").unwrap();
    assert!(is_google(&meta));
    assert_eq!(meta.label, "Google, owner@example.com");
    assert_eq!(accounts(&lockbox).len(), 1);
    // Signing in again keeps one item, and its old pass is not used.
    seed_pass("mine", meta.updated_at, "planted-old");
    keep(
        &lockbox,
        &pending("mine"),
        &answer(Some("planted-refresh-2")),
    )
    .unwrap();
    assert_eq!(accounts(&lockbox).len(), 1);
    let updated = lockbox.meta("mine").unwrap().updated_at;
    assert!(passes().get("mine", updated).is_none());
    assert_eq!(Client::of_item(&lockbox, "mine").unwrap().id, ID);
}

#[tokio::test]
async fn a_pass_in_memory_still_goes_through_the_lockbox() {
    let (_tmp, lockbox) = rig();
    let pending = Pending {
        client: client(),
        item: "frozen".into(),
        verifier: Zeroizing::new("v".into()),
        redirect: String::new(),
        born: Instant::now(),
    };
    keep(&lockbox, &pending, &answer(Some("planted-refresh"))).unwrap();
    let meta = lockbox.meta("frozen").unwrap();
    seed_pass("frozen", meta.updated_at, "planted-pass");
    let open = || lockbox.open("frozen", &hq_lockbox::Who::Hq, Access::Read, "look");
    let signed = pass(&open().unwrap()).await.unwrap();
    assert_eq!(signed.token.as_str(), "planted-pass");
    assert!(signed.edits_only_its_own_files());
    lockbox.freeze().unwrap();
    assert!(open().is_err());
}

#[test]
fn a_pass_that_leaves_hq_can_only_look() {
    let all = Reach::ReadAndSave.scopes();
    let only = looking_scopes(&all).unwrap();
    assert!(only.contains("gmail.readonly") && only.contains("drive.readonly"));
    assert!(only.split(' ').all(|s| s.ends_with(".readonly")), "{only}");
    assert!(only_looks(&only));
    // Google said it gave more than was asked for, or did not say.
    assert!(!only_looks(&all));
    assert!(!only_looks(""));
    assert!(looking_scopes("https://www.googleapis.com/auth/drive").is_err());
}
