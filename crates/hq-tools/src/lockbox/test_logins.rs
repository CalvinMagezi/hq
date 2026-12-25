//! The website logins the tests of the signing-in tools share: a process has one Lockbox, set once.

use std::sync::{Arc, OnceLock};

use hq_lockbox::{FileKey, Kind, Lockbox, NewItem, Secret, SendAs, field};

pub(crate) const PASSWORD: &str = "planted-pass-word-1";

/// `news`, `shop` and `staging` on, `old` off, each at `https://<name>.example.com`.
pub(crate) fn install() {
    static DIR: OnceLock<tempfile::TempDir> = OnceLock::new();
    DIR.get_or_init(|| {
        let tmp = tempfile::tempdir().unwrap();
        let key = Arc::new(FileKey(tmp.path().join("key")));
        let lockbox = Lockbox::new(tmp.path().join("lockbox"), key);
        for name in ["news", "shop", "staging", "old"] {
            let item = NewItem {
                name: name.into(),
                label: format!("{name}.example.com"),
                kind: Kind::WebsiteLogin,
                origins: vec![format!("https://{name}.example.com")],
                send_as: SendAs::Nowhere,
                on: name != "old",
            };
            let secret = Secret::new()
                .with(field::USERNAME, "sam@example.com".to_string())
                .and_then(|s| s.with(field::PASSWORD, PASSWORD.to_string()))
                .unwrap();
            lockbox.put(&item, &secret, false).unwrap();
        }
        hq_lockbox::install(lockbox);
        tmp
    });
}
