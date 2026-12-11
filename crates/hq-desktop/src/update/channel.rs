//! The signed description of the newest Mac app (`desktop-channel.json`), and which build this app
//! is. The Release workflow writes the description, signs it with the release key and attaches it
//! to `channel-main` (docs/DESKTOP.md, "Updates"); nothing here trusts a byte of it before the
//! signature checks out.

use serde::{Deserialize, Serialize};

/// The release key every HQ download is signed with. A test key never reaches a build.
pub const RELEASE_KEY: &str = include_str!("../../../../release/minisign.pub");

/// The most a description may weigh; a real one is under 1 KB.
pub const MAX_DESCRIPTION_BYTES: usize = 16 * 1024;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ChannelError {
    #[error("the update description is not signed by the release key: {0}")]
    Signature(String),
    #[error("the update description cannot be read: {0}")]
    Malformed(String),
    #[error("the update description is older than one already seen (seq {got} after {seen})")]
    Replayed { got: u64, seen: u64 },
}

/// One download the update makes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Artifact {
    pub name: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

/// `desktop-channel.json`, schema 1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Description {
    pub schema: u32,
    pub version: String,
    pub tag: String,
    pub git_sha: String,
    pub seq: u64,
    pub issued_at: String,
    pub app: Artifact,
    pub hq: Artifact,
}

impl Description {
    /// The release number, the `N` of `x.y.z-main.N`.
    pub fn number(&self) -> Option<u64> {
        release_number(&self.version)
    }
}

/// Checks `signature` (a `.minisig`) over `body` with `key`, then reads and checks the fields.
/// `seen` is the highest `seq` this app has accepted before; a lower one is a replay.
pub fn verify(
    key: &str,
    body: &[u8],
    signature: &[u8],
    seen: u64,
) -> Result<Description, ChannelError> {
    if body.len() > MAX_DESCRIPTION_BYTES {
        return Err(ChannelError::Malformed("it is too large".into()));
    }
    let key = hq_update::verify::parse_public_key(key)
        .map_err(|e| ChannelError::Signature(e.to_string()))?;
    hq_update::verify::verify(&key, "desktop-channel.json", body, signature)
        .map_err(|e| ChannelError::Signature(e.to_string()))?;
    let d: Description =
        serde_json::from_slice(body).map_err(|e| ChannelError::Malformed(e.to_string()))?;
    if d.schema != 1 {
        return Err(ChannelError::Malformed(format!(
            "schema {} is not one this app reads",
            d.schema
        )));
    }
    if d.number().is_none() {
        return Err(ChannelError::Malformed(format!(
            "version {} is not a main build",
            d.version
        )));
    }
    for a in [&d.app, &d.hq] {
        if !plain_name(&a.name) {
            return Err(ChannelError::Malformed(format!("bad file name {}", a.name)));
        }
        if a.sha256.len() != 64
            || !a
                .sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(ChannelError::Malformed(format!(
                "bad sha256 for {}",
                a.name
            )));
        }
        if !a.url.starts_with("https://") || !a.url.ends_with(&format!("/{}", a.name)) {
            return Err(ChannelError::Malformed(format!("bad url for {}", a.name)));
        }
    }
    if d.seq < seen {
        return Err(ChannelError::Replayed { got: d.seq, seen });
    }
    Ok(d)
}

fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'))
}

/// `N` from `0.9.1-main.N` (or `v0.9.1-main.N`).
pub fn release_number(version: &str) -> Option<u64> {
    let (_, n) = version.rsplit_once("-main.")?;
    n.parse().ok()
}

/// Which build this app is. A release build knows its version and commit (the Release workflow
/// sets them at build time); a build from source knows neither.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Build {
    pub version: Option<String>,
    pub git_sha: Option<String>,
}

impl Build {
    pub fn new(version: Option<&str>, git_sha: Option<&str>) -> Self {
        let keep = |s: Option<&str>| s.map(str::trim).filter(|s| !s.is_empty()).map(String::from);
        Self {
            version: keep(version),
            git_sha: keep(git_sha),
        }
    }

    /// A release build has a main release number.
    pub fn number(&self) -> Option<u64> {
        self.version.as_deref().and_then(release_number)
    }

    /// How the window names this build: `main.1003`, or `a build from source`.
    pub fn label(&self) -> String {
        match self.number() {
            Some(n) => format!("main.{n}"),
            None => "a build from source".into(),
        }
    }
}

/// Whether `d` is an update for `build`. A build from source is always offered the release (that
/// is how it moves onto the update path); a release build only a higher number.
pub fn is_newer(d: &Description, build: &Build) -> bool {
    match (d.number(), build.number()) {
        (Some(theirs), Some(ours)) => theirs > ours,
        (Some(_), None) => true,
        _ => false,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use base64::Engine;
    use blake2::{Blake2b512, Digest};
    use ed25519_dalek::{Signer as _, SigningKey};

    pub struct Signer {
        sk: SigningKey,
        id: [u8; 8],
    }

    impl Signer {
        pub fn new(seed: u8) -> Self {
            Self {
                sk: SigningKey::from_bytes(&[seed; 32]),
                id: [seed; 8],
            }
        }

        pub fn public(&self) -> String {
            let mut bin = b"Ed".to_vec();
            bin.extend_from_slice(&self.id);
            bin.extend_from_slice(self.sk.verifying_key().as_bytes());
            let b64 = base64::engine::general_purpose::STANDARD.encode(bin);
            format!("untrusted comment: test key\n{b64}\n")
        }

        pub fn sign(&self, data: &[u8]) -> Vec<u8> {
            let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
            let sig = self.sk.sign(&Blake2b512::digest(data)).to_bytes();
            let mut bin = b"ED".to_vec();
            bin.extend_from_slice(&self.id);
            bin.extend_from_slice(&sig);
            let comment = "t=1";
            let mut global = sig.to_vec();
            global.extend_from_slice(comment.as_bytes());
            let global = self.sk.sign(&global).to_bytes();
            format!(
                "untrusted comment: signature\n{}\ntrusted comment: {comment}\n{}\n",
                b64(&bin),
                b64(&global)
            )
            .into_bytes()
        }
    }

    pub fn description(n: u64, seq: u64) -> Description {
        let v = format!("0.9.1-main.{n}");
        let dl = format!("https://example.com/acme/hq/releases/download/v{v}");
        let app = format!("hq-desktop-{v}-darwin-aarch64.tar.gz");
        let hq = format!("hq-{v}-darwin-aarch64.tar.gz");
        Description {
            schema: 1,
            tag: format!("v{v}"),
            version: v,
            git_sha: "a".repeat(40),
            seq,
            issued_at: "2026-12-08T05:00:00Z".into(),
            app: Artifact {
                url: format!("{dl}/{app}"),
                name: app,
                sha256: "b".repeat(64),
                size: 10,
            },
            hq: Artifact {
                url: format!("{dl}/{hq}"),
                name: hq,
                sha256: "c".repeat(64),
                size: 10,
            },
        }
    }

    #[test]
    fn the_release_key_is_compiled_in() {
        assert!(hq_update::verify::parse_public_key(RELEASE_KEY).is_ok());
    }

    #[test]
    fn a_signed_description_is_read() {
        let s = Signer::new(7);
        let body = serde_json::to_vec(&description(1003, 50)).unwrap();
        let d = verify(&s.public(), &body, &s.sign(&body), 10).unwrap();
        assert_eq!(d.number(), Some(1003));
    }

    #[test]
    fn another_key_or_a_changed_byte_is_refused() {
        let s = Signer::new(7);
        let body = serde_json::to_vec(&description(1003, 50)).unwrap();
        let sig = s.sign(&body);
        let other = Signer::new(8);
        assert!(matches!(
            verify(&other.public(), &body, &sig, 0),
            Err(ChannelError::Signature(_))
        ));
        let mut changed = body.clone();
        let at = changed.iter().position(|b| *b == b'3').unwrap();
        changed[at] = b'4';
        assert!(matches!(
            verify(&s.public(), &changed, &sig, 0),
            Err(ChannelError::Signature(_))
        ));
        // The real key never accepts a test signature.
        assert!(verify(RELEASE_KEY, &body, &sig, 0).is_err());
    }

    #[test]
    fn an_older_seq_is_a_replay() {
        let s = Signer::new(7);
        let body = serde_json::to_vec(&description(1003, 50)).unwrap();
        assert_eq!(
            verify(&s.public(), &body, &s.sign(&body), 51),
            Err(ChannelError::Replayed { got: 50, seen: 51 })
        );
        assert!(verify(&s.public(), &body, &s.sign(&body), 50).is_ok());
    }

    #[test]
    fn signed_but_odd_fields_are_refused() {
        let s = Signer::new(7);
        let check = |d: Description| {
            let body = serde_json::to_vec(&d).unwrap();
            verify(&s.public(), &body, &s.sign(&body), 0)
        };
        let mut d = description(1, 1);
        d.app.name = "../AgentHQ.tar.gz".into();
        assert!(check(d).is_err());
        let mut d = description(1, 1);
        d.hq.url = "http://example.com/x/hq-0.9.1-main.1-darwin-aarch64.tar.gz".into();
        assert!(check(d).is_err());
        let mut d = description(1, 1);
        d.hq.sha256 = "B".repeat(64);
        assert!(check(d).is_err());
        let mut d = description(1, 1);
        d.version = "0.9.1".into();
        assert!(check(d).is_err());
        let mut d = description(1, 1);
        d.schema = 2;
        assert!(check(d).is_err());
    }

    #[test]
    fn which_builds_are_offered_the_release() {
        let d = description(1003, 1);
        assert!(is_newer(
            &d,
            &Build::new(Some("0.9.1-main.1000"), Some("abc"))
        ));
        assert!(!is_newer(&d, &Build::new(Some("0.9.1-main.1003"), None)));
        assert!(!is_newer(&d, &Build::new(Some("0.9.1-main.1004"), None)));
        let source = Build::new(None, Some(""));
        assert!(is_newer(&d, &source));
        assert_eq!(source.label(), "a build from source");
        assert_eq!(Build::new(Some("0.9.1-main.996"), None).label(), "main.996");
        assert_eq!(release_number("v0.9.1-main.1000"), Some(1000));
    }
}
