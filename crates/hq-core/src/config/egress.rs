//! `egress:`: which model providers and outside agents may read which vault folders.
//!
//! ```yaml
//! egress:
//!   rules:
//!     - "Notebooks/Finances = anthropic"  # Anthropic, and models on this machine
//!     - "Family = local"                  # models on this machine only
//! ```
//!
//! No rules means no limits: the ledger still records what went where. A rule names a vault
//! folder (a bare name also matches under `Notebooks/`) and who may read it. The most specific
//! rule wins. `local`, a model on this machine, is always allowed, and a line with no `=` allows
//! nothing else. A rule is one line so the chat's `config_edit` card can show it whole. This
//! module only decides; `hq_tools::egress_gate` applies it.

use serde::{Deserialize, Serialize};

use super::{BackendEntry, BackendKind, HqConfig};

/// A model on this machine. Always allowed.
pub const LOCAL: &str = "local";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EgressConfig {
    /// `<folder> = <name>, <name>`. A name is `local`, a provider (`anthropic`, `openai`,
    /// `google`, `copilot`, `openrouter`, `kimi`, `opencode`), a backend's name or host, or an
    /// outside agent's actor id.
    #[serde(default)]
    pub rules: Vec<String>,
}

/// Who would receive what is read: every one of `members` must be allowed. A model session has
/// one member per backend it can fall back to; an outside agent is one member.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Audience {
    pub members: Vec<Recipient>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recipient {
    /// The name shown in the ledger.
    pub name: String,
    /// Other names a rule may use for it (backend name, host).
    pub aliases: Vec<String>,
}

impl Recipient {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            aliases: Vec::new(),
        }
    }

    fn allowed_by(&self, allowed: &[&str]) -> bool {
        self.name == LOCAL
            || std::iter::once(&self.name)
                .chain(&self.aliases)
                .any(|n| allowed.iter().any(|a| a.eq_ignore_ascii_case(n)))
    }
}

/// Why a note may not be handed over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// The rule's folder, as the owner wrote it.
    pub folder: String,
    /// The first recipient the rule leaves out.
    pub who: String,
}

impl Refusal {
    /// One line the model and the owner both read.
    pub fn message(&self) -> String {
        format!(
            "held back: the owner's rule for the folder \"{}\" does not allow {} to read it \
             (egress.rules)",
            self.folder, self.who
        )
    }
}

impl Audience {
    pub fn one(recipient: Recipient) -> Self {
        Self {
            members: vec![recipient],
        }
    }

    /// The names, for the ledger and for people.
    pub fn describe(&self) -> String {
        if self.members.is_empty() {
            return LOCAL.to_string();
        }
        let mut names: Vec<&str> = self.members.iter().map(|m| m.name.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        names.join(", ")
    }

    /// Nothing leaves this machine.
    pub fn is_local(&self) -> bool {
        self.members.iter().all(|m| m.name == LOCAL)
    }
}

/// A path or folder as lower-cased components: `.`, empty parts and `..` resolved, either slash,
/// so another spelling of the same file does not walk around a rule.
fn parts(raw: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in raw.trim().split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            p => out.push(p.to_lowercase()),
        }
    }
    out
}

/// How many components of `path` the rule's folder covers, or `None` when it does not.
fn covers(folder: &[String], path: &[String]) -> Option<usize> {
    if folder.is_empty() {
        return None;
    }
    if path.starts_with(folder) {
        return Some(folder.len());
    }
    // `Finances` also means `Notebooks/Finances`.
    (path.first().is_some_and(|p| p == "notebooks") && path[1..].starts_with(folder))
        .then_some(folder.len() + 1)
}

/// One rule line as its folder and the names it allows. The folder is everything before the last
/// `=`; a line with none names a folder only this machine's models may read.
pub fn split_rule(line: &str) -> (&str, Vec<&str>) {
    let (folder, names) = line.rsplit_once('=').unwrap_or((line, ""));
    let names = names
        .split(',')
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .collect();
    (folder.trim(), names)
}

impl EgressConfig {
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// The most specific rule covering `path` (vault-relative). Of two lines for one folder, the
    /// later one stands.
    pub fn rule_for(&self, path: &str) -> Option<(&str, Vec<&str>)> {
        let path = parts(path);
        self.rules
            .iter()
            .map(|line| split_rule(line))
            .filter_map(|(folder, allowed)| {
                covers(&parts(folder), &path).map(|n| (n, folder, allowed))
            })
            .max_by_key(|(n, _, _)| *n)
            .map(|(_, folder, allowed)| (folder, allowed))
    }

    /// Why `audience` may not read `path`, or `None` when it may.
    pub fn refusal(&self, path: &str, audience: &Audience) -> Option<Refusal> {
        let (folder, allowed) = self.rule_for(path)?;
        audience
            .members
            .iter()
            .find(|m| !m.allowed_by(&allowed))
            .map(|m| Refusal {
                folder: folder.to_string(),
                who: m.name.clone(),
            })
    }
}

/// The host of a URL, lower case, without credentials or port.
fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest.split(['/', '\\', '?', '#']).next()?;
    let authority = authority.rsplit('@').next()?;
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next()?,
        None => authority.split(':').next()?,
    };
    (!host.is_empty()).then(|| host.trim_end_matches('.').to_ascii_lowercase())
}

fn is_loopback(host: &str) -> bool {
    host == "localhost"
        || host == "::1"
        || host
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// The company behind a host, or the host itself when HQ does not know it.
fn vendor_of_host(host: &str) -> String {
    const KNOWN: [(&str, &str); 11] = [
        ("anthropic.com", "anthropic"),
        ("openai.com", "openai"),
        ("googleapis.com", "google"),
        ("githubcopilot.com", "copilot"),
        ("openrouter.ai", "openrouter"),
        ("kimi.com", "kimi"),
        ("moonshot.ai", "kimi"),
        ("opencode.ai", "opencode"),
        ("deepseek.com", "deepseek"),
        ("groq.com", "groq"),
        ("cerebras.ai", "cerebras"),
    ];
    if is_loopback(host) {
        return LOCAL.to_string();
    }
    KNOWN
        .iter()
        .find(|(domain, _)| host == *domain || host.ends_with(&format!(".{domain}")))
        .map_or_else(|| host.to_string(), |(_, vendor)| (*vendor).to_string())
}

/// Where a backend's prompts go.
pub fn backend_recipient(entry: &BackendEntry) -> Recipient {
    let host = entry.resolved_endpoint().as_deref().and_then(host_of);
    let name = match entry.kind {
        BackendKind::GithubCopilotApi | BackendKind::GithubCopilotCli => "copilot".to_string(),
        // A unix socket is a model a paired machine lends, or one on this machine.
        _ if entry.unix_socket.is_some() => LOCAL.to_string(),
        _ => match &host {
            Some(host) => vendor_of_host(host),
            None => match entry.kind {
                BackendKind::Openrouter => "openrouter".to_string(),
                BackendKind::KimiCode => "kimi".to_string(),
                BackendKind::OpencodeGo => "opencode".to_string(),
                BackendKind::AnthropicCompatible => "anthropic".to_string(),
                // Nowhere to say: named after itself, so no rule lets it through by accident.
                _ => entry.name.clone(),
            },
        },
    };
    let mut aliases = vec![entry.name.clone(), format!("backend:{}", entry.name)];
    aliases.extend(host.filter(|h| !is_loopback(h)));
    Recipient { name, aliases }
}

/// Where a session on HQ's own brain can send what it reads: every backend it can fall back to,
/// or, with no `backends:` chain, every provider that holds a key. `pinned` is the one backend of
/// a session fixed to it.
pub fn model_audience(config: &HqConfig, pinned: Option<&str>) -> Audience {
    let backends = &config.backends;
    let entry = |name: &str| {
        backends
            .backends
            .iter()
            .find(|b| b.name == name && b.enabled)
    };
    if let Some(found) = pinned.and_then(entry) {
        return Audience::one(backend_recipient(found));
    }
    let mut members: Vec<Recipient> = Vec::new();
    if backends.is_configured() {
        std::iter::once(&backends.primary)
            .chain(&backends.fallbacks)
            .chain(std::iter::once(&backends.background))
            .filter_map(|n| entry(n))
            .for_each(|e| members.push(backend_recipient(e)));
    } else if !config.local_only {
        let keys: [(&str, &Option<String>, &str); 9] = [
            (
                "openrouter",
                &config.openrouter_api_key,
                "OPENROUTER_API_KEY",
            ),
            ("anthropic", &config.anthropic_api_key, "ANTHROPIC_API_KEY"),
            ("google", &config.google_ai_api_key, "GEMINI_API_KEY"),
            ("cerebras", &config.cerebras_api_key, "CEREBRAS_API_KEY"),
            ("groq", &config.groq_api_key, "GROQ_API_KEY"),
            ("deepseek", &config.deepseek_api_key, "DEEPSEEK_API_KEY"),
            ("openai", &config.openai_api_key, "OPENAI_API_KEY"),
            ("kimi", &config.kimi_code_api_key, "KIMI_API_KEY"),
            (
                "opencode",
                &config.opencode_go_api_key,
                "OPENCODE_GO_API_KEY",
            ),
        ];
        for (name, key, var) in keys {
            let set = |s: &str| !s.trim().is_empty();
            if key.as_deref().is_some_and(set) || std::env::var(var).is_ok_and(|v| set(&v)) {
                members.push(Recipient::new(name));
            }
        }
        for p in config.providers.iter().filter(|p| p.enabled) {
            let host = host_of(&p.api_base).unwrap_or_default();
            members.push(Recipient {
                name: vendor_of_host(&host),
                aliases: vec![p.name.clone(), format!("provider:{}", p.name)],
            });
        }
    }
    if members.is_empty() {
        // No key and no chain: HQ can only be talking to a model here, unless a session was
        // handed a provider HQ does not know, which a rule must not let through.
        members.push(Recipient::new(if config.local_only {
            LOCAL
        } else {
            "unknown provider"
        }));
    }
    Audience { members }
}

/// An outside agent over MCP: its actor id, plus the company its client name points at. An agent
/// HQ cannot place is named by its actor id alone, so only a rule naming that id lets it in.
pub fn agent_audience(actor: Option<&str>, client: Option<&str>) -> Audience {
    const CLIENTS: [(&str, &str); 8] = [
        ("claude", "anthropic"),
        ("codex", "openai"),
        ("chatgpt", "openai"),
        ("openai", "openai"),
        ("copilot", "copilot"),
        ("gemini", "google"),
        ("antigravity", "google"),
        ("kimi", "kimi"),
    ];
    let lower = client.unwrap_or_default().to_ascii_lowercase();
    let vendor = CLIENTS
        .iter()
        .find(|(word, _)| lower.contains(word))
        .map(|(_, v)| (*v).to_string());
    let actor = actor.map(str::to_string);
    let name = vendor
        .clone()
        .or_else(|| actor.clone())
        .unwrap_or_else(|| "unknown agent".to_string());
    let aliases = actor.into_iter().filter(|a| *a != name).collect();
    Audience::one(Recipient { name, aliases })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> EgressConfig {
        serde_yaml::from_str(
            "rules:\n  - Finances = anthropic\n  - Family\n  - Notebooks/Finances/Shared = openai, anthropic",
        )
        .unwrap()
    }

    fn audience(names: &[&str]) -> Audience {
        Audience {
            members: names.iter().map(|n| Recipient::new(*n)).collect(),
        }
    }

    #[test]
    fn a_rule_matches_its_folder_however_the_path_is_spelled() {
        let rules = rules();
        for path in [
            "Finances/a.md",
            "Notebooks/Finances/a.md",
            "notebooks/FINANCES/a.md",
            "./Notebooks//Finances/a.md",
            "Notebooks/Other/../Finances/a.md",
            "Notebooks\\Finances\\a.md",
        ] {
            assert_eq!(
                rules.rule_for(path).map(|r| r.0),
                Some("Finances"),
                "{path}"
            );
        }
        for path in [
            "Notebooks/FinancesOld/a.md",
            "Notebooks/Projects/Finances.md",
        ] {
            assert_eq!(rules.rule_for(path), None, "{path}");
        }
    }

    #[test]
    fn the_most_specific_rule_wins_and_every_recipient_must_be_allowed() {
        let rules = rules();
        let shared = "Notebooks/Finances/Shared/a.md";
        assert_eq!(rules.refusal(shared, &audience(&["openai"])), None);
        let held = rules.refusal("Finances/a.md", &audience(&["anthropic", "openrouter"]));
        assert_eq!(held.unwrap().who, "openrouter");
        assert_eq!(rules.refusal("Family/a.md", &audience(&[LOCAL])), None);
        assert!(
            rules
                .refusal("Family/a.md", &audience(&["anthropic"]))
                .is_some()
        );
        assert_eq!(rules.refusal("Projects/a.md", &audience(&["anyone"])), None);
    }

    #[test]
    fn a_backend_is_named_by_who_runs_it_and_matched_by_name_or_host() {
        let backends = serde_yaml::from_str(
            "primary: main\nfallbacks: [spare, desk]\nbackends:\n  - {name: main, kind: anthropic-compatible}\n  - {name: spare, kind: openai-compatible, endpoint: 'https://api.example.com/v1'}\n  - {name: desk, kind: openai-compatible, endpoint: 'http://127.0.0.1:11434/v1'}\n  - {name: unused, kind: openrouter}\n",
        )
        .unwrap();
        let config = HqConfig {
            backends,
            ..Default::default()
        };
        let all = model_audience(&config, None);
        assert_eq!(all.describe(), "anthropic, api.example.com, local");
        let rules: EgressConfig =
            serde_yaml::from_str("rules: ['Finances = anthropic, spare']").unwrap();
        assert_eq!(rules.refusal("Finances/a.md", &all), None);
        assert_eq!(model_audience(&config, Some("desk")).describe(), LOCAL);
    }

    #[test]
    fn an_outside_agent_is_placed_by_its_client_or_only_by_its_id() {
        let rules: EgressConfig =
            serde_yaml::from_str("rules: ['Finances = anthropic, pr_laptop']").unwrap();
        let read = |actor, client| rules.refusal("Finances/a.md", &agent_audience(actor, client));
        assert_eq!(read(None, Some("claude-code/2.1")), None);
        assert_eq!(read(Some("pr_laptop"), Some("something/1")), None);
        assert_eq!(
            read(Some("pr_other"), Some("codex/1")).unwrap().who,
            "openai"
        );
        assert_eq!(read(None, None).unwrap().who, "unknown agent");
    }
}
