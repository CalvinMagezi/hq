use super::*;
use crate::secret_targets::FileVault;
use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::sync::Mutex;

/// A random-looking value that must never show up anywhere but the vault entry.
const CANARY_PASS: &str = "canary-pass-7f3a91c2e8";
const CANARY_USER: &str = "canary-user-5d2b0e";

/// A vault in memory that records which entries were read and can refuse a write.
#[derive(Default)]
struct MemVault {
    items: Mutex<HashMap<String, String>>,
    reads: Mutex<Vec<String>>,
    fail_put: Mutex<Option<String>>,
}

impl SecretVault for MemVault {
    fn put(&self, _service: &str, name: &str, value: &str) -> Result<(), Fail> {
        if self.fail_put.lock().unwrap().as_deref() == Some(name) {
            return Err(fail("keychain_failed", "refused"));
        }
        self.items.lock().unwrap().insert(name.into(), value.into());
        Ok(())
    }
    fn get(&self, _service: &str, name: &str) -> Result<Option<String>, Fail> {
        self.reads.lock().unwrap().push(name.into());
        Ok(self.items.lock().unwrap().get(name).cloned())
    }
    fn delete(&self, _service: &str, name: &str) -> Result<(), Fail> {
        self.items.lock().unwrap().remove(name);
        Ok(())
    }
}

fn origins(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn new_login<'a>(name: &'a str, sites: &'a [String]) -> NewLogin<'a> {
    NewLogin {
        name,
        label: "Acme admin",
        origins: sites,
        username: CANARY_USER,
        password: CANARY_PASS,
    }
}

#[test]
fn names_are_plain() {
    for ok in ["a", "acme_admin", "bank2", "x_y_z"] {
        assert!(check_name(ok).is_ok(), "{ok}");
    }
    for bad in [
        "",
        "Acme",
        "1bank",
        "_x",
        "x_",
        "a__b",
        "a-b",
        "a b",
        "a/b",
        "../x",
        &"a".repeat(33),
    ] {
        assert!(check_name(bad).is_err(), "{bad}");
    }
}

#[test]
fn origins_are_exact() {
    assert_eq!(
        parse_origin("https://App.Example.com/").unwrap(),
        "https://app.example.com"
    );
    assert_eq!(
        parse_origin("https://example.com:443").unwrap(),
        "https://example.com"
    );
    assert_eq!(
        parse_origin("https://example.com:8443").unwrap(),
        "https://example.com:8443"
    );
    assert_eq!(
        parse_origin("http://localhost:3000").unwrap(),
        "http://localhost:3000"
    );
    assert_eq!(
        parse_origin("http://127.0.0.1").unwrap(),
        "http://127.0.0.1"
    );
    // A look-alike comes out in punycode, so it never equals the plain name.
    let lookalike = parse_origin("https://bücher.example").unwrap();
    assert_eq!(lookalike, "https://xn--bcher-kva.example");
    for bad in [
        "example.com",
        "https://*.example.com",
        "https://example.com/login",
        "https://example.com/?next=/",
        "https://example.com/#x",
        "https://user:pw@example.com",
        "http://example.com",
        "http://localhost.example.com",
        "ftp://example.com",
        "javascript:alert(1)",
        "",
    ] {
        assert!(parse_origin(bad).is_err(), "{bad}");
    }
}

#[test]
fn add_list_remove_with_files_in_the_right_mode() {
    let dir = tempfile::tempdir().unwrap();
    let vault_root = dir.path().join("secrets");
    let vault = FileVault::new(vault_root.clone());
    let index = default_index_path(dir.path());
    let logins = Logins::new(&vault, index.clone());
    let sites = origins(&["https://app.example.com", "https://app.example.com/"]);
    let entry = logins.add(&new_login("acme_admin", &sites)).unwrap();
    assert_eq!(entry.origins, vec!["https://app.example.com"]);
    assert_eq!(logins.list().unwrap(), vec![entry]);
    assert_eq!(
        fs::metadata(&index).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(index.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    // The index names a login and its sites. It holds no value.
    let text = fs::read_to_string(&index).unwrap();
    assert!(!text.contains(CANARY_PASS) && !text.contains(CANARY_USER));
    assert!(logins.remove("acme_admin").unwrap());
    assert!(logins.list().unwrap().is_empty());
    assert!(!logins.remove("acme_admin").unwrap());
    let left: Vec<_> = fs::read_dir(vault_root.join(SERVICE)).unwrap().collect();
    assert!(left.is_empty(), "removing a login left entries behind");
}

#[test]
fn a_bad_new_login_is_refused_and_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let vault = MemVault::default();
    let logins = Logins::new(&vault, default_index_path(dir.path()));
    let sites = origins(&["https://app.example.com"]);
    let base = || new_login("acme_admin", &sites);
    let none: Vec<String> = Vec::new();
    let nine: Vec<String> = (0..9)
        .map(|i| format!("https://s{i}.example.com"))
        .collect();
    let cases: Vec<NewLogin<'_>> = vec![
        NewLogin {
            password: "abc",
            ..base()
        },
        NewLogin {
            password: "pass\nword1",
            ..base()
        },
        NewLogin {
            username: "",
            ..base()
        },
        NewLogin {
            label: "  ",
            ..base()
        },
        NewLogin {
            name: "Bad Name",
            ..base()
        },
        NewLogin {
            origins: &none,
            ..base()
        },
        NewLogin {
            origins: &nine,
            ..base()
        },
    ];
    for case in &cases {
        assert!(logins.add(case).is_err());
    }
    assert!(vault.items.lock().unwrap().is_empty());
    assert!(logins.list().unwrap().is_empty());
}

#[test]
fn an_existing_name_is_not_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let vault = MemVault::default();
    let logins = Logins::new(&vault, default_index_path(dir.path()));
    let sites = origins(&["https://app.example.com"]);
    logins.add(&new_login("acme_admin", &sites)).unwrap();
    let again = logins.add(&new_login("acme_admin", &sites)).unwrap_err();
    assert_eq!(again.code, "exists");
}

#[test]
fn a_failed_write_takes_back_what_was_written() {
    let dir = tempfile::tempdir().unwrap();
    let vault = MemVault::default();
    *vault.fail_put.lock().unwrap() = Some("acme_admin__meta".into());
    let logins = Logins::new(&vault, default_index_path(dir.path()));
    let sites = origins(&["https://app.example.com"]);
    assert!(logins.add(&new_login("acme_admin", &sites)).is_err());
    assert!(vault.items.lock().unwrap().is_empty());
    assert!(logins.list().unwrap().is_empty());
}

#[test]
fn reveal_checks_the_origin_before_touching_a_secret() {
    let dir = tempfile::tempdir().unwrap();
    let vault = MemVault::default();
    let logins = Logins::new(&vault, default_index_path(dir.path()));
    let sites = origins(&["https://app.example.com"]);
    logins.add(&new_login("acme_admin", &sites)).unwrap();
    vault.reads.lock().unwrap().clear();

    let pass = logins
        .reveal("acme_admin", PASSWORD, "https://app.example.com")
        .unwrap();
    assert_eq!(pass.as_str(), CANARY_PASS);
    vault.reads.lock().unwrap().clear();

    for wrong in [
        "https://example.com",
        "https://login.app.example.com",
        "https://app.example.com:8443",
        "http://app.example.com",
        "https://xn--pp-xka.example.com",
        "not an origin",
    ] {
        let err = logins.reveal("acme_admin", PASSWORD, wrong).unwrap_err();
        assert!(!err.message.contains(CANARY_PASS) && !err.message.contains(CANARY_USER));
    }
    let reads = vault.reads.lock().unwrap().clone();
    assert!(
        reads.iter().all(|r| r.ends_with("__meta")),
        "a refused origin read a secret entry: {reads:?}"
    );
    assert!(
        logins
            .reveal("acme_admin", "cookie", "https://app.example.com")
            .is_err()
    );
    assert!(
        logins
            .reveal("nobody", PASSWORD, "https://app.example.com")
            .is_err()
    );
}

#[test]
fn an_edited_index_cannot_add_a_site() {
    let dir = tempfile::tempdir().unwrap();
    let vault = MemVault::default();
    let index = default_index_path(dir.path());
    let logins = Logins::new(&vault, index.clone());
    let sites = origins(&["https://app.example.com"]);
    logins.add(&new_login("acme_admin", &sites)).unwrap();

    let edited = fs::read_to_string(&index)
        .unwrap()
        .replace("https://app.example.com", "https://evil.example.net");
    fs::write(&index, edited).unwrap();
    let err = logins
        .check_origin("acme_admin", "https://evil.example.net")
        .unwrap_err();
    assert_eq!(err.code, "index_mismatch");
    let err = logins
        .check_origin("acme_admin", "https://app.example.com")
        .unwrap_err();
    assert_eq!(err.code, "index_mismatch");

    fs::remove_file(&index).unwrap();
    let err = logins
        .check_origin("acme_admin", "https://app.example.com")
        .unwrap_err();
    assert_eq!(err.code, "index_mismatch");
}

#[test]
fn a_listing_never_carries_a_value() {
    let dir = tempfile::tempdir().unwrap();
    let vault = MemVault::default();
    let logins = Logins::new(&vault, default_index_path(dir.path()));
    let sites = origins(&["https://app.example.com"]);
    logins.add(&new_login("acme_admin", &sites)).unwrap();
    let shown = serde_json::to_string(&logins.list().unwrap()).unwrap();
    assert!(!shown.contains(CANARY_PASS) && !shown.contains(CANARY_USER));
    assert!(!shown.contains("password"));
}

/// Saved by an HQ from before entries were encrypted.
fn plain_login(vault: &MemVault, index: &Path, name: &str) {
    let sites = origins(&["https://app.example.com"]);
    let meta = Meta {
        label: "Acme admin".into(),
        origins: sites.clone(),
        created: 1,
    };
    for (field, value) in [
        (USERNAME, CANARY_USER.to_string()),
        (PASSWORD, CANARY_PASS.to_string()),
        (META, serde_json::to_string(&meta).unwrap()),
    ] {
        vault
            .put(SERVICE, &entry_name(name, field), &value)
            .unwrap();
    }
    let entry = Entry {
        name: name.into(),
        label: meta.label,
        origins: sites,
        created: 1,
    };
    fs::create_dir_all(index.parent().unwrap()).unwrap();
    let text = serde_json::json!({ "logins": [entry] }).to_string();
    fs::write(index, text).unwrap();
}

/// What another program that can read the vault gets is not the login, whenever it was saved.
#[test]
fn the_vault_holds_no_value_anyone_else_can_use() {
    let dir = tempfile::tempdir().unwrap();
    let index = dir.path().join("browser/logins.json");
    let vault = MemVault::default();
    plain_login(&vault, &index, "old");
    let logins = Logins::new(&vault, index.clone());
    let sites = origins(&["https://app.example.com"]);
    logins.add(&new_login("new", &sites)).unwrap();
    for (name, stored) in vault.items.lock().unwrap().iter() {
        assert!(is_sealed(stored), "{name}");
        for value in [CANARY_USER, CANARY_PASS, "example.com"] {
            assert!(!stored.contains(value), "{name}");
        }
    }
    for name in ["old", "new"] {
        let password = logins.reveal(name, PASSWORD, "https://app.example.com");
        assert_eq!(password.unwrap().as_str(), CANARY_PASS);
    }
    let key = dir.path().join("browser/logins.key");
    let mode = fs::metadata(&key).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn an_entry_somebody_put_there_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let vault = MemVault::default();
    let logins = Logins::new(&vault, dir.path().join("browser/logins.json"));
    let sites = origins(&["https://app.example.com"]);
    logins.add(&new_login("a", &sites)).unwrap();
    logins.add(&new_login("b", &sites)).unwrap();
    let (a, b) = (entry_name("a", PASSWORD), entry_name("b", PASSWORD));
    let of_b = vault.get(SERVICE, &b).unwrap().unwrap();
    // Another login's value, and a plain one.
    for planted in [of_b.as_str(), "guessable"] {
        vault.put(SERVICE, &a, planted).unwrap();
        let e = logins.reveal("a", PASSWORD, &sites[0]).unwrap_err();
        assert_eq!(e.code, "login_unreadable");
        assert!(!e.message.contains(CANARY_PASS));
    }
}
