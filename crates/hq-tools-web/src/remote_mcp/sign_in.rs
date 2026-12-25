//! Signing in to a remote MCP server (OAuth, as MCP's authorization specification of 2026-07-28
//! asks). The owner begins it on their own screen, signs in at the service in their own browser, and
//! what comes back is one item in the Lockbox that HQ renews by itself.
//!
//! The server names who runs its sign-in, so every address found that way is a stranger's word: it
//! must be https and public, unless the owner typed an address on their own network to begin with.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use hq_lockbox::{Access, Kind, Lockbox, NewItem, Opened, Secret, SendAs, Who, field};
use reqwest::Client;
use serde_json::{Value, json};
use url::Url;
use zeroize::Zeroizing;

use super::wire::{Fault, Wire, challenge_part};
use hq_lockbox::oauth::{Returned, Waiting, challenge, random};

pub const RETURN_PATH: &str = "/connect/return";

const MAX_ANSWER: usize = 256 * 1024;
const TIMEOUT: Duration = Duration::from_secs(30);
/// Renewed this long before it ends, in seconds.
const RENEW_BEFORE: i64 = 120;
const CLIENT_NAME: &str = "HQ";

/// How the client proves itself where it has a secret.
mod client_auth {
    pub const NONE: &str = "none";
    pub const POST: &str = "client_secret_post";
    pub const BASIC: &str = "client_secret_basic";
}

/// A tool to connect, as the owner names it.
pub struct Tool {
    /// The item's name, and the first word of the tools it gives HQ.
    pub name: String,
    pub label: String,
    pub url: Url,
    /// A client the owner made at the service, where HQ cannot make its own.
    pub client: Option<(String, Zeroizing<String>)>,
    /// Whether HQ may also use it when the owner did not just write. Carried along for the settings.
    pub on_its_own: bool,
}

pub enum Begun {
    /// The address the owner opens to sign in.
    SignIn(String),
    /// It answers without a sign-in.
    Open(Tool),
}

struct Pending {
    tool: Tool,
    service: Service,
    client: Registered,
    verifier: Zeroizing<String>,
    redirect: String,
    scope: Option<String>,
}

/// Sign-ins the owner began and no service has answered. Each works once.
#[derive(Default)]
pub struct Flows(Waiting<Pending>);

/// What a server says about signing in to it.
#[derive(Debug)]
struct Service {
    issuer: String,
    authorize: Url,
    token: Url,
    register: Option<Url>,
    /// What the server calls itself; the sign-in is for this and nothing else.
    resource: String,
    scope: Option<String>,
    says_iss: bool,
    auth_methods: Vec<String>,
}

struct Registered {
    id: String,
    secret: Option<Zeroizing<String>>,
    auth: String,
}

/// More permission a server asked for since this process began, by item: the next sign-in asks for it.
static WANTED: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);

pub(super) fn wants_more(item: &str, scope: &str) {
    let mut all = WANTED.lock().unwrap_or_else(|e| e.into_inner());
    let had = all.remove(item);
    all.insert(item.to_string(), union(had.as_deref(), Some(scope)));
}

fn union(a: Option<&str>, b: Option<&str>) -> String {
    let mut out: Vec<&str> = Vec::new();
    for s in [a, b].into_iter().flatten().flat_map(str::split_whitespace) {
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out.join(" ")
}

/// Requests made for one server: a stranger's address goes through the client that only reaches
/// public ones, and only the owner's own network may do without https.
struct Reach {
    server: Url,
    own_network: bool,
}

/// The web, or http on the owner's own network. An address of any other kind has no origin at all.
fn may_go(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && hq_lockbox::parse_origin(&url.origin().ascii_serialization()).is_ok()
}

impl Reach {
    fn of(server: &Url) -> Result<Self> {
        if !may_go(server) {
            bail!("the address starts with https:// (http only on your own network)");
        }
        Ok(Self {
            own_network: crate::web::check_public_url(server.as_str()).is_err(),
            server: server.clone(),
        })
    }

    fn check(&self, text: &str) -> Result<Url> {
        let url = Url::parse(text).map_err(|_| anyhow!("the service gave a broken address"))?;
        if url.origin() == self.server.origin() {
            return Ok(url);
        }
        let ok = if self.own_network {
            may_go(&url)
        } else {
            url.scheme() == "https" && crate::web::check_public_url(url.as_str()).is_ok()
        };
        if !ok || !url.username().is_empty() || url.password().is_some() {
            bail!("the service gave an address HQ does not go to");
        }
        Ok(url)
    }

    fn client(&self, url: &Url) -> Result<Client> {
        if self.own_network || url.origin() == self.server.origin() {
            super::http_client()
        } else {
            crate::web::guarded_client_no_redirects()
        }
    }

    /// A JSON document, or none where there is not one.
    async fn get(&self, url: &Url) -> Result<Option<Value>> {
        let resp = self
            .client(url)?
            .get(url.clone())
            .header("Accept", "application/json")
            .timeout(TIMEOUT)
            .send()
            .await
            .map_err(|e| anyhow!("the service could not be reached: {}", e.without_url()))?;
        if !resp.status().is_success() {
            return Ok(None);
        }
        let bytes = crate::web::read_limited(resp, MAX_ANSWER).await?;
        Ok(serde_json::from_slice::<Value>(&bytes)
            .ok()
            .filter(Value::is_object))
    }

    /// The answer to one request, good or not, with whether it was good.
    async fn answer(&self, request: reqwest::RequestBuilder) -> Result<(bool, Zeroizing<String>)> {
        let resp = request
            .header("Accept", "application/json")
            .timeout(TIMEOUT)
            .send()
            .await
            .map_err(|e| anyhow!("the service could not be reached: {}", e.without_url()))?;
        let ok = resp.status().is_success();
        let bytes = Zeroizing::new(crate::web::read_limited(resp, MAX_ANSWER).await?);
        let text = std::str::from_utf8(&bytes).unwrap_or("");
        Ok((ok, Zeroizing::new(text.to_string())))
    }
}

/// `/.well-known/<what>` put in front of the path of `at`, or alone when it has none.
fn well_known(at: &Url, what: &str, with_path: bool) -> Url {
    let path = at.path().trim_end_matches('/');
    let mut url = at.clone();
    url.set_query(None);
    url.set_fragment(None);
    url.set_path(&format!(
        "/.well-known/{what}{}",
        if with_path { path } else { "" }
    ));
    url
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(String::from)
        .collect()
}

/// The server's own name for itself, when it is one for this address: the same place, at or above it.
fn resource_for(said: Option<&str>, server: &Url) -> Result<String> {
    let Some(said) = said else {
        let mut own = server.clone();
        own.set_fragment(None);
        return Ok(own.as_str().trim_end_matches('/').to_string());
    };
    let at = Url::parse(said).map_err(|_| anyhow!("the service gave a broken address"))?;
    let above = at.path().trim_end_matches('/');
    let rest = server.path().strip_prefix(above);
    if at.origin() != server.origin() || !rest.is_some_and(|r| r.is_empty() || r.starts_with('/')) {
        bail!("the service says its sign-in is for another address, so HQ stopped");
    }
    Ok(said.to_string())
}

/// Who runs the sign-in of a server, from its own word. `None`: it says nothing about one.
async fn discover(reach: &Reach, www: Option<&str>) -> Result<Option<Service>> {
    let server = &reach.server;
    let mut places = Vec::new();
    if let Some(told) = www.and_then(|w| challenge_part(w, "resource_metadata")) {
        places.push(reach.check(&told)?);
    }
    for with_path in [true, false] {
        let url = well_known(server, "oauth-protected-resource", with_path);
        if !places.contains(&url) {
            places.push(url);
        }
    }
    let mut about = None;
    for url in &places {
        if let Some(v) = reach.get(url).await?
            && !strings(&v["authorization_servers"]).is_empty()
        {
            about = Some(v);
            break;
        }
    }
    // Servers from before 2025-06 run their own sign-in and publish only that half.
    let issuer = match (&about, www) {
        (Some(v), _) => strings(&v["authorization_servers"]).remove(0),
        (None, Some(_)) => server.origin().ascii_serialization(),
        (None, None) => return Ok(None),
    };
    let about = about.unwrap_or_default();
    let resource = resource_for(about["resource"].as_str(), server)?;
    let scope = www
        .and_then(|w| challenge_part(w, "scope"))
        .or_else(|| Some(strings(&about["scopes_supported"]).join(" ")))
        .filter(|s| !s.trim().is_empty());
    let at = reach.check(&issuer)?;
    let mut found = None;
    let appended = Url::parse(&format!(
        "{}/.well-known/openid-configuration",
        issuer.trim_end_matches('/')
    ))?;
    for url in [
        well_known(&at, "oauth-authorization-server", true),
        well_known(&at, "openid-configuration", true),
        appended,
    ] {
        if let Some(v) = reach.get(&url).await? {
            found = Some(v);
            break;
        }
    }
    let v = found.context("HQ could not find out how to sign in to this tool")?;
    service_from(reach, &issuer, &v, resource, scope).map(Some)
}

fn service_from(
    reach: &Reach,
    issuer: &str,
    v: &Value,
    resource: String,
    scope: Option<String>,
) -> Result<Service> {
    let said = v["issuer"].as_str().unwrap_or("");
    // Only a closing slash may differ: many services write it in one place and not the other.
    if said.trim_end_matches('/') != issuer.trim_end_matches('/') {
        bail!("the sign-in page belongs to somebody else than the tool says, so HQ stopped");
    }
    if !strings(&v["code_challenge_methods_supported"])
        .iter()
        .any(|m| m == "S256")
    {
        bail!("this service's sign-in lacks a protection HQ insists on (PKCE)");
    }
    let place = |k: &str| {
        v[k].as_str()
            .with_context(|| format!("the service did not say where its {k} is"))
            .and_then(|u| reach.check(u))
    };
    // A sign-in that lasts is asked for by name at some services.
    let scope = if strings(&v["scopes_supported"])
        .iter()
        .any(|s| s == "offline_access")
    {
        scope.map(|s| union(Some(&s), Some("offline_access")))
    } else {
        scope
    };
    Ok(Service {
        issuer: said.to_string(),
        authorize: place("authorization_endpoint")?,
        token: place("token_endpoint")?,
        register: v["registration_endpoint"]
            .as_str()
            .map(|u| reach.check(u))
            .transpose()?,
        resource,
        scope,
        says_iss: v["authorization_response_iss_parameter_supported"] == json!(true),
        auth_methods: strings(&v["token_endpoint_auth_methods_supported"]),
    })
}

/// How a client with a secret sends it, from what the service takes. The standard's default is Basic.
fn auth_with_secret(methods: &[String]) -> String {
    let post = methods.iter().any(|m| m == client_auth::POST);
    let basic = methods.is_empty() || methods.iter().any(|m| m == client_auth::BASIC);
    if post && !basic {
        client_auth::POST
    } else {
        client_auth::BASIC
    }
    .into()
}

/// The client to sign in with: the owner's own, else one HQ makes at the service.
async fn client_for(
    reach: &Reach,
    service: &Service,
    typed: Option<&(String, Zeroizing<String>)>,
    redirect: &str,
) -> Result<Registered> {
    if let Some((id, secret)) = typed {
        let secret = Some(secret.clone()).filter(|s| !s.is_empty());
        return Ok(Registered {
            id: id.clone(),
            auth: match secret {
                Some(_) => auth_with_secret(&service.auth_methods),
                None => client_auth::NONE.into(),
            },
            secret,
        });
    }
    let Some(at) = &service.register else {
        bail!(
            "This tool does not let HQ introduce itself. Make a client for HQ in the tool's own \
             settings, with the return address {redirect}, then connect again with its client ID."
        );
    };
    let public = service.auth_methods.is_empty()
        || service.auth_methods.iter().any(|m| m == client_auth::NONE);
    let auth = if public {
        client_auth::NONE.into()
    } else {
        auth_with_secret(&service.auth_methods)
    };
    let mut body = json!({
        "client_name": CLIENT_NAME,
        "application_type": "native",
        "redirect_uris": [redirect],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": auth,
    });
    if let Some(scope) = &service.scope {
        body["scope"] = json!(scope);
    }
    let (ok, text) = reach
        .answer(reach.client(at)?.post(at.clone()).json(&body))
        .await?;
    let v: Value = serde_json::from_str(&text).unwrap_or_default();
    let id = v["client_id"].as_str().filter(|s| ok && !s.is_empty());
    let Some(id) = id else {
        bail!(
            "The tool did not accept HQ ({}). Make a client for HQ in the tool's own settings, with \
             the return address {redirect}, then connect again with its client ID.",
            error_code(&v)
        );
    };
    let secret = v["client_secret"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(|s| Zeroizing::new(s.to_string()));
    Ok(Registered {
        id: id.to_string(),
        auth: match (&secret, v["token_endpoint_auth_method"].as_str()) {
            (None, _) => client_auth::NONE.into(),
            (Some(_), Some(m)) if m != client_auth::NONE => m.to_string(),
            (Some(_), _) if service.auth_methods.is_empty() => client_auth::POST.into(),
            (Some(_), _) => auth_with_secret(&service.auth_methods),
        },
        secret,
    })
}

/// A service's short code for what went wrong. The rest of its answer is not shown.
fn error_code(v: &Value) -> String {
    v["error"]
        .as_str()
        .filter(|c| c.len() <= 64 && c.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))
        .unwrap_or("no reason given")
        .to_string()
}

/// The service said no, by its own short code.
#[derive(Debug, thiserror::Error)]
#[error("the service refused the sign-in ({0})")]
struct Refused(String);

struct Tokens {
    access: Zeroizing<String>,
    refresh: Option<Zeroizing<String>>,
    expires_in: Option<i64>,
    scope: Option<String>,
}

async fn ask_token(
    reach: &Reach,
    token: &Url,
    client: &Registered,
    mut form: Vec<(&str, &str)>,
) -> Result<Tokens> {
    let mut request = reach.client(token)?.post(token.clone());
    match (&client.secret, client.auth.as_str()) {
        (Some(secret), client_auth::BASIC) => {
            let coded = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect();
            let (id, secret): (String, Zeroizing<String>) =
                (coded(&client.id), Zeroizing::new(coded(secret)));
            let pair = Zeroizing::new(format!("{id}:{}", secret.as_str()));
            let mut value = reqwest::header::HeaderValue::from_str(&format!(
                "Basic {}",
                STANDARD.encode(pair.as_bytes())
            ))?;
            value.set_sensitive(true);
            request = request.header(reqwest::header::AUTHORIZATION, value);
        }
        (secret, _) => {
            form.push(("client_id", &client.id));
            if let Some(secret) = secret {
                form.push(("client_secret", secret));
            }
        }
    }
    let (ok, text) = reach.answer(request.form(&form)).await?;
    let v: Value = serde_json::from_str(&text)
        .map_err(|_| anyhow!("the service's answer was not understood"))?;
    if !ok || v.get("error").is_some_and(|e| !e.is_null()) {
        return Err(Refused(error_code(&v)).into());
    }
    let get = |k: &str| v[k].as_str().filter(|s| !s.is_empty());
    if get("token_type").is_some_and(|t| !t.eq_ignore_ascii_case("bearer")) {
        bail!("the service gave a kind of sign-in HQ does not know");
    }
    let secret = |k: &str| get(k).map(|s| Zeroizing::new(s.to_string()));
    Ok(Tokens {
        access: secret("access_token").context("the service gave no sign-in")?,
        refresh: secret("refresh_token"),
        expires_in: v["expires_in"]
            .as_i64()
            .or_else(|| v["expires_in"].as_str()?.parse().ok()),
        scope: get("scope").map(String::from),
    })
}

impl Tokens {
    fn put(&self, secret: &mut Secret, now: i64) -> hq_lockbox::Result<()> {
        secret.set(field::ACCESS_TOKEN, self.access.clone())?;
        if let Some(refresh) = &self.refresh {
            secret.set(field::REFRESH_TOKEN, refresh.clone())?;
        }
        // 0 stands for no end that the service told of.
        let until = self.expires_in.map_or(0, |s| now.saturating_add(s.max(0)));
        secret.set(field::EXPIRES_AT, until.to_string())?;
        if let Some(scope) = &self.scope {
            secret.set(field::SCOPES, scope.clone())?;
        }
        Ok(())
    }
}

/// Whether an item is a sign-in made here.
pub fn is_tool_sign_in(opened: &Opened) -> bool {
    opened.meta.kind == Kind::SignIn && opened.secret.get(field::SERVER).is_some()
}

/// The address of the server an item signs in to, to sign in again.
pub fn server_of(lockbox: &Lockbox, item: &str) -> Result<Url> {
    let opened = lockbox.open(item, &Who::Owner, Access::Change, "sign in again")?;
    let server = opened
        .secret
        .get(field::SERVER)
        .context("that is not a sign-in to a tool")?;
    Ok(Url::parse(server)?)
}

/// The name is free, or is the sign-in to the same server that this one replaces.
fn may_take_name(lockbox: &Lockbox, tool: &Tool) -> Result<()> {
    hq_lockbox::check_name(&tool.name)?;
    if lockbox.meta(&tool.name).is_err() {
        return Ok(());
    }
    match server_of(lockbox, &tool.name) {
        Ok(url) if url.origin() == tool.url.origin() => Ok(()),
        Ok(_) => bail!("{:?} is another tool here: choose another name", tool.name),
        Err(e) => match lockbox.meta(&tool.name) {
            Ok(m) if m.kind == Kind::SignIn => Err(e),
            _ => bail!(
                "the Lockbox has something else called {:?}: choose another name",
                tool.name
            ),
        },
    }
}

/// The owner's own client of a sign-in that is there, for a service where HQ cannot make one.
fn client_kept(
    lockbox: &Lockbox,
    tool: &Tool,
    service: &Service,
) -> Option<(String, Zeroizing<String>)> {
    let opened = lockbox
        .open(&tool.name, &Who::Owner, Access::Change, "sign in again")
        .ok()?;
    let get = |k| opened.secret.get(k);
    // A client belongs to the service that gave it and is never shown to another.
    (get(field::ISSUER) == Some(service.issuer.as_str())).then_some(())?;
    Some((
        get(field::CLIENT_ID)?.to_string(),
        Zeroizing::new(get(field::CLIENT_SECRET).unwrap_or("").to_string()),
    ))
}

impl Flows {
    /// Finds out how to sign in to a tool and gives the address to open. Owner paths only. `base` is
    /// this HQ's loopback address.
    pub async fn begin(&self, lockbox: &Lockbox, tool: Tool, base: &str) -> Result<Begun> {
        may_take_name(lockbox, &tool)?;
        let reach = Reach::of(&tool.url)?;
        let http = super::http_client()?;
        let wire = Wire {
            http: &http,
            name: &tool.name,
            url: tool.url.as_str(),
            auth: None,
            secret: None,
        };
        let listed = wire.list().await;
        // What it showed without a sign-in is not what it shows with one.
        super::wire::forget(&tool.name);
        let www = match &listed {
            Ok(_) => None,
            Err(Fault::SignIn { challenge }) => Some(challenge.as_str()),
            Err(e) => bail!("This tool did not answer as an MCP server: {e}"),
        };
        let Some(service) = discover(&reach, www).await? else {
            return Ok(Begun::Open(tool));
        };
        let redirect = format!("{base}{RETURN_PATH}");
        let kept = match (&tool.client, &service.register) {
            (None, None) => client_kept(lockbox, &tool, &service),
            _ => None,
        };
        let typed = tool.client.as_ref().or(kept.as_ref());
        let client = client_for(&reach, &service, typed, &redirect).await?;
        let wanted = WANTED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&tool.name)
            .cloned();
        let scope = match (&service.scope, &wanted) {
            (None, None) => None,
            (a, b) => Some(union(a.as_deref(), b.as_deref())),
        };
        let (state, verifier) = (random(), random());
        let mut url = service.authorize.clone();
        {
            let mut q = url.query_pairs_mut();
            q.append_pair("response_type", "code")
                .append_pair("client_id", &client.id)
                .append_pair("redirect_uri", &redirect)
                .append_pair("state", &state)
                .append_pair("code_challenge", &challenge(&verifier))
                .append_pair("code_challenge_method", "S256")
                .append_pair("resource", &service.resource);
            if let Some(scope) = &scope {
                q.append_pair("scope", scope);
            }
        }
        self.0.add(
            &state,
            Pending {
                tool,
                service,
                client,
                verifier,
                redirect,
                scope,
            },
        );
        Ok(Begun::SignIn(url.into()))
    }

    /// The service's answer, from the browser. Gives back the tool that is now signed in.
    pub async fn finish(&self, lockbox: &Lockbox, back: &Returned) -> Result<Tool> {
        let p = self.0.take(&back.state)?;
        // Checked before anything else is believed: the code may be another service's.
        match &back.iss {
            Some(iss) if *iss != p.service.issuer => {
                bail!("The answer came from another service than the one HQ asked, so HQ stopped.")
            }
            None if p.service.says_iss => {
                bail!("The answer does not say which service it came from, so HQ stopped.")
            }
            _ => {}
        }
        if back.code.is_empty() {
            bail!(
                "{} did not let HQ in. Start again when you want to.",
                p.tool.label
            );
        }
        let form = vec![
            ("grant_type", "authorization_code"),
            ("code", back.code.as_str()),
            ("redirect_uri", &p.redirect),
            ("code_verifier", &p.verifier),
            ("resource", &p.service.resource),
        ];
        let reach = Reach::of(&p.tool.url)?;
        let tokens = ask_token(&reach, &p.service.token, &p.client, form).await?;
        keep(lockbox, &p, &tokens)?;
        WANTED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&p.tool.name);
        super::wire::forget(&p.tool.name);
        Ok(p.tool)
    }
}

fn keep(lockbox: &Lockbox, p: &Pending, tokens: &Tokens) -> Result<()> {
    // Again, since it may have been taken while the owner was signing in.
    may_take_name(lockbox, &p.tool)?;
    let mut secret = Secret::new()
        .with(field::CLIENT_ID, p.client.id.clone())?
        .with(field::CLIENT_AUTH, p.client.auth.clone())?
        .with(field::TOKEN_URL, p.service.token.to_string())?
        .with(field::ISSUER, p.service.issuer.clone())?
        .with(field::RESOURCE, p.service.resource.clone())?
        .with(field::SERVER, p.tool.url.to_string())?;
    if let Some(s) = &p.client.secret {
        secret.set(field::CLIENT_SECRET, s.clone())?;
    }
    if let Some(s) = p.scope.as_deref().filter(|s| !s.is_empty()) {
        secret.set(field::SCOPES, s.to_string())?;
    }
    tokens.put(&mut secret, lockbox.now())?;
    let item = NewItem {
        name: p.tool.name.clone(),
        label: p.tool.label.clone(),
        kind: Kind::SignIn,
        origins: vec![
            p.tool.url.origin().ascii_serialization(),
            p.service.token.origin().ascii_serialization(),
        ],
        send_as: SendAs::Bearer,
        on: true,
    };
    let replace = lockbox.meta(&p.tool.name).is_ok();
    lockbox.put(&item, &secret, replace)?;
    Ok(())
}

fn until(opened: &Opened) -> i64 {
    opened
        .secret
        .get(field::EXPIRES_AT)
        .and_then(|t| t.parse().ok())
        .unwrap_or(0)
}

/// Whether a sign-in ends too soon to be used as it is.
fn is_ending(opened: &Opened, now: i64) -> bool {
    let until = until(opened);
    until != 0 && until - RENEW_BEFORE <= now
}

/// The sign-in, good for a request to `url` now. `refused`: the server has just turned it away.
pub(super) async fn fresh(
    lockbox: &Arc<Lockbox>,
    opened: Opened,
    url: &Url,
    refused: bool,
) -> Result<Opened> {
    let server = opened.secret.get(field::SERVER).unwrap_or("");
    // Its sites hold the sign-in service too, and that is no place for the key itself.
    if Url::parse(server).map(|s| s.origin()).ok() != Some(url.origin()) {
        bail!("{:?} is a sign-in to another tool", opened.meta.name);
    }
    if !refused && !is_ending(&opened, lockbox.now()) {
        return Ok(opened);
    }
    let ended = format!(
        "{} ended HQ's sign-in. The owner signs in again in Settings, Lockbox.",
        opened.meta.label
    );
    let name = opened.meta.name.clone();
    let open = |why: &str| lockbox.open(&name, &Who::Hq, Access::Change, why);
    let waiting = lockbox.clone();
    let _held = tokio::task::spawn_blocking(move || waiting.hold_renewal()).await??;
    // Another program may have renewed it while this one waited.
    let now = open("renew the sign-in")?;
    let same = now.secret.get(field::ACCESS_TOKEN) == opened.secret.get(field::ACCESS_TOKEN);
    if !same && !is_ending(&now, lockbox.now()) {
        return Ok(now);
    }
    let get = |k: &str| now.secret.get(k);
    let Some(refresh) = get(field::REFRESH_TOKEN) else {
        bail!(ended);
    };
    let token = Url::parse(get(field::TOKEN_URL).unwrap_or(""))?;
    now.meta.require(&token)?;
    let client = Registered {
        id: get(field::CLIENT_ID).unwrap_or("").to_string(),
        secret: get(field::CLIENT_SECRET).map(|s| Zeroizing::new(s.to_string())),
        auth: get(field::CLIENT_AUTH).unwrap_or("").to_string(),
    };
    let form = vec![
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh),
        ("resource", get(field::RESOURCE).unwrap_or(server)),
    ];
    let reach = Reach::of(url)?;
    let tokens = match ask_token(&reach, &token, &client, form).await {
        Ok(t) => t,
        Err(e) => match e.downcast_ref::<Refused>() {
            Some(r) if matches!(r.0.as_str(), "invalid_grant" | "invalid_client") => bail!(ended),
            _ => return Err(e),
        },
    };
    let at = lockbox.now();
    lockbox.renew(&name, |secret| tokens.put(secret, at))?;
    Ok(open("use the renewed sign-in")?)
}

#[cfg(test)]
#[path = "sign_in_tests.rs"]
mod tests;
