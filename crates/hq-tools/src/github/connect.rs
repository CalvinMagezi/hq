//! Connecting GitHub in the browser: GitHub makes the owner's own App from a manifest, the owner
//! installs it and signs in to it, and the sign-in goes into the Lockbox (`account`). Signing in
//! again later is one press. A connection in use stays until a new one has signed in.

use anyhow::{Context as _, Result, bail};
use hq_lockbox::oauth::{Waiting, challenge, random};
use serde_json::Value;
use url::Url;
use zeroize::Zeroizing;

use crate::github_user::account::{self, SignedIn};

use super::app::{
    AppClient, AppRecord, KEY_FILE, NEXT_FILE, SIGNED_IN_PATH, TokenRefused, valid_code,
};

/// Sign-ins the owner began and GitHub has not answered. Each works once.
#[derive(Default)]
pub struct SignIns(Waiting<Zeroizing<String>>);

/// What the browser does next to connect, or to sign in again.
#[derive(Debug, PartialEq, Eq)]
pub enum NextStep {
    /// There is no App to sign in to: GitHub makes one from the manifest.
    Create,
    /// The App is made and not installed on the owner's account yet.
    Install(String),
    /// Sign in as the owner.
    Authorize(String),
}

/// The App a sign-in is for.
struct Target {
    record: AppRecord,
    client_secret: Zeroizing<String>,
    pem: Zeroizing<String>,
    /// Made just now, not the one in use.
    fresh: bool,
}

/// What a finished sign-in connected.
#[derive(Debug)]
pub struct Connected {
    pub login: String,
}

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

impl AppClient {
    /// The App waiting for its sign-in, else the one the Lockbox is signed in to.
    fn target(&self) -> Result<Option<Target>> {
        if let Some(next) = self.store().next() {
            return Ok(Some(Target {
                record: next.record,
                client_secret: next.client_secret.into(),
                pem: next.pem.into(),
                fresh: true,
            }));
        }
        let (Some(lockbox), Some(_)) = (self.store().lockbox(), self.store().signed_in()) else {
            return Ok(None);
        };
        let Some(record) = self.store().load().filter(|r| !r.needs_reconnect) else {
            return Ok(None);
        };
        Ok(Some(Target {
            record,
            client_secret: account::client_secret(lockbox)?,
            pem: account::app_key(lockbox)?.into(),
            fresh: false,
        }))
    }

    /// Whether an App was made and still waits for the owner to finish.
    pub fn waiting_for_sign_in(&self) -> bool {
        self.store().next().is_some()
    }

    /// Where the browser goes to connect. `base` is this HQ's loopback address.
    pub async fn next_step(&self, sign_ins: &SignIns, base: &str) -> Result<NextStep> {
        let Some(target) = self.target()? else {
            return Ok(NextStep::Create);
        };
        match self.installation_of(&target.pem, &target.record).await {
            Ok(Some(_)) => Ok(NextStep::Authorize(self.authorize_url(
                sign_ins,
                &target.record,
                base,
            )?)),
            Ok(None) => Ok(NextStep::Install(target.record.install_url())),
            // The App was deleted on GitHub: forget the one that waited, and make another.
            Err(e) if e.downcast_ref::<TokenRefused>() == Some(&TokenRefused::Reconnect) => {
                if target.fresh {
                    self.store().drop_files(&[NEXT_FILE])?;
                }
                Ok(NextStep::Create)
            }
            Err(e) => Err(e),
        }
    }

    fn authorize_url(&self, sign_ins: &SignIns, record: &AppRecord, base: &str) -> Result<String> {
        let (state, verifier) = (random(), random());
        let url = Url::parse_with_params(
            &format!("{}/login/oauth/authorize", self.web_base()),
            &[
                ("client_id", record.client_id.as_str()),
                ("redirect_uri", &format!("{base}{SIGNED_IN_PATH}")),
                ("state", state.as_str()),
                ("code_challenge", &challenge(&verifier)),
                ("code_challenge_method", "S256"),
            ],
        )?;
        sign_ins.0.add(&state, verifier);
        Ok(url.into())
    }

    /// Who a pass belongs to.
    async fn login_of(&self, access: &str) -> Result<String> {
        let (client, base) = self.http();
        let resp = client
            .get(format!("{base}user"))
            .header("Accept", "application/vnd.github+json")
            .bearer_auth(access)
            .send()
            .await?;
        let status = resp.status();
        if !status.is_success() {
            bail!("GitHub would not say who signed in ({})", status.as_u16());
        }
        let user: Value = resp.json().await?;
        text(&user, "login").context("GitHub would not say who signed in")
    }

    /// GitHub's answer to the sign-in: keeps it in the Lockbox and puts the new App in use.
    pub async fn sign_in(
        &self,
        sign_ins: &SignIns,
        base: &str,
        state: &str,
        code: &str,
    ) -> Result<Connected> {
        let verifier = sign_ins.0.take(state)?;
        if !valid_code(code) {
            bail!("GitHub did not let HQ in. Start again when you want to.");
        }
        let lockbox = self
            .store()
            .lockbox()
            .context("this HQ has no Lockbox to keep the sign-in in")?;
        let target = self.target()?.context("start connecting GitHub again")?;
        let token_url = Url::parse(&format!("{}/login/oauth/access_token", self.web_base()))?;
        let redirect = format!("{base}{SIGNED_IN_PATH}");
        let form = [
            ("client_id", target.record.client_id.as_str()),
            ("client_secret", target.client_secret.as_str()),
            ("code", code),
            ("redirect_uri", redirect.as_str()),
            ("code_verifier", verifier.as_str()),
        ];
        let tokens = account::ask(&token_url, &form).await?;
        let login = self.login_of(tokens.access()).await?;
        let owner = &target.record.owner_login;
        // Anybody can authorize an App; only its owner's account is the connection.
        if !login.eq_ignore_ascii_case(owner) {
            bail!(
                "you signed in to GitHub as {login}, but this App is {owner}'s. Sign in to \
                 GitHub as {owner}, then connect again."
            );
        }
        let Some((installation, selection)) =
            self.installation_of(&target.pem, &target.record).await?
        else {
            bail!(
                "the App is not installed yet. Install it at {}, then connect again.",
                target.record.install_url()
            );
        };
        let api_base = self.http().1;
        account::keep(
            lockbox,
            &SignedIn {
                login: &login,
                client_id: &target.record.client_id,
                client_secret: &target.client_secret,
                app_key: &target.pem,
                tokens: &tokens,
                api_base,
                web_base: self.web_base(),
                token_url: &token_url,
            },
        )?;
        let mut record = target.record;
        record.installation_id = Some(installation);
        record.repository_selection = selection;
        record.needs_reconnect = false;
        self.store().save_record(&record)?;
        // The key is in the Lockbox now, and an older one is not used again.
        self.store().drop_files(&[KEY_FILE, NEXT_FILE])?;
        Ok(Connected { login })
    }
}

#[cfg(test)]
#[path = "connect_tests.rs"]
mod tests;
