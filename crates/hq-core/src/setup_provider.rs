//! The providers a first-run setup can configure, shared by `hq onboard` and the web setup screen.

use crate::config::HqConfig;

pub const CHEAP_OPENROUTER_MODEL: &str = "openai/gpt-6-luna";
pub const CHEAP_ANTHROPIC_MODEL: &str = "anthropic/claude-haiku-5.5";
pub const CHEAP_GOOGLE_MODEL: &str = "google/gemini-2.5-flash";
pub const CHEAP_OPENCODE_GO_MODEL: &str = "opencode-go/deepseek-v4.1-flash";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupProvider {
    #[default]
    OpenRouter,
    Anthropic,
    Google,
    OpencodeGo,
}

impl SetupProvider {
    /// A fresh install starts on a low-cost model because every turn carries a large
    /// system prompt and tool schema; users opt in to premium models later.
    pub fn cheap_model(self) -> &'static str {
        match self {
            Self::OpenRouter => CHEAP_OPENROUTER_MODEL,
            Self::Anthropic => CHEAP_ANTHROPIC_MODEL,
            Self::Google => CHEAP_GOOGLE_MODEL,
            Self::OpencodeGo => CHEAP_OPENCODE_GO_MODEL,
        }
    }

    pub fn set_key(self, config: &mut HqConfig, key: String) {
        match self {
            Self::OpenRouter => config.openrouter_api_key = Some(key),
            Self::Anthropic => config.anthropic_api_key = Some(key),
            Self::Google => config.google_ai_api_key = Some(key),
            Self::OpencodeGo => config.opencode_go_api_key = Some(key),
        }
    }

    /// The variable HQ reads the key from when it is not in the config file: what the phone app
    /// seals a key under. Google's is the one `KeyedProviders` looks at first among its two.
    pub fn env_name(self) -> &'static str {
        match self {
            Self::OpenRouter => "OPENROUTER_API_KEY",
            Self::Anthropic => "ANTHROPIC_API_KEY",
            Self::Google => "GEMINI_API_KEY",
            Self::OpencodeGo => "OPENCODE_GO_API_KEY",
        }
    }

    /// The name a person types or a payload carries: `openrouter`, `anthropic`, `google` or `opencode_go`.
    pub fn word(self) -> &'static str {
        match self {
            Self::OpenRouter => "openrouter",
            Self::Anthropic => "anthropic",
            Self::Google => "google",
            Self::OpencodeGo => "opencode_go",
        }
    }
}

impl std::str::FromStr for SetupProvider {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s
            .trim()
            .to_ascii_lowercase()
            .replace(['_', '-'], "")
            .as_str()
        {
            "openrouter" => Ok(Self::OpenRouter),
            "anthropic" => Ok(Self::Anthropic),
            "google" => Ok(Self::Google),
            "opencodego" => Ok(Self::OpencodeGo),
            _ => Err(format!(
                "{s:?} is not a provider HQ can set up: use openrouter, anthropic, google or opencode_go"
            )),
        }
    }
}

/// The longest text accepted as a provider key.
pub const MAX_KEY_CHARS: usize = 512;

/// The key with surrounding space trimmed, or `None` when the text cannot be a key: empty, too
/// long, or holding a space or a control character.
pub fn clean_key(raw: &str) -> Option<String> {
    let key = raw.trim();
    let junk = key.is_empty()
        || key.chars().count() > MAX_KEY_CHARS
        || key.chars().any(|c| c.is_whitespace() || c.is_control());
    (!junk).then(|| key.to_string())
}

/// The first model key: it also moves a stock or local default model onto that provider's
/// cheap model, so the next turn has something to answer with. Shared by the web setup screen
/// and a key someone provisioned (`hq provision receive`).
pub fn first_key_patch(config: &mut HqConfig, provider: SetupProvider, key: String) {
    provider.set_key(config, key);
    start_on(config, provider, None);
}

/// The model half of [`first_key_patch`], for a key kept outside the config file (the phone seals
/// it): a default model nobody chose moves to `model`, or to the provider's low-cost one, and a
/// model the person picked stays.
pub fn start_on(config: &mut HqConfig, provider: SetupProvider, model: Option<String>) {
    if config.default_model == ROUTER_DEFAULT_MODEL || config.default_model.starts_with("ollama/") {
        config.default_model = model.unwrap_or_else(|| provider.cheap_model().to_string());
    }
    config.apply_cloud_key_flip(true);
}

/// Provider whose cheap model a fresh config should start on: OpenRouter when its key is
/// present or nothing else is, otherwise the single direct provider that has a key.
pub fn default_provider(openrouter: bool, anthropic: bool, google: bool) -> SetupProvider {
    match (openrouter, anthropic, google) {
        (false, true, _) => SetupProvider::Anthropic,
        (false, false, true) => SetupProvider::Google,
        _ => SetupProvider::OpenRouter,
    }
}

/// The router alias a config carries until someone picks a model.
const ROUTER_DEFAULT_MODEL: &str = "relay";

/// Which providers hold a key, in the order `default_provider` takes them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyedProviders {
    pub openrouter: bool,
    pub anthropic: bool,
    pub google: bool,
    pub opencode_go: bool,
}

impl KeyedProviders {
    /// Which providers hold a key in `config` or in the conventional variables the router reads
    /// (`env` looks one up). A blank value counts as unset.
    pub fn of(config: &HqConfig, env: impl Fn(&str) -> Option<String>) -> Self {
        let set = |k: &Option<String>| k.as_deref().is_some_and(|k| !k.trim().is_empty());
        let in_env = |names: &[&str]| {
            names
                .iter()
                .any(|n| env(n).is_some_and(|v| !v.trim().is_empty()))
        };
        Self {
            openrouter: set(&config.openrouter_api_key) || in_env(&["OPENROUTER_API_KEY"]),
            anthropic: set(&config.anthropic_api_key) || in_env(&["ANTHROPIC_API_KEY"]),
            google: set(&config.google_ai_api_key)
                || in_env(&["GOOGLE_AI_API_KEY", "GEMINI_API_KEY"]),
            opencode_go: set(&config.opencode_go_api_key) || in_env(&["OPENCODE_GO_API_KEY"]),
        }
    }

    fn any(self) -> bool {
        self.openrouter || self.anthropic || self.google || self.opencode_go
    }

    fn has(self, provider: SetupProvider) -> bool {
        match provider {
            SetupProvider::OpenRouter => self.openrouter,
            SetupProvider::Anthropic => self.anthropic,
            SetupProvider::Google => self.google,
            SetupProvider::OpencodeGo => self.opencode_go,
        }
    }
}

/// The provider whose cheap model `model` is, when it is one a setup writes.
fn cheap_model_provider(model: &str) -> Option<SetupProvider> {
    [
        SetupProvider::OpenRouter,
        SetupProvider::Anthropic,
        SetupProvider::Google,
        SetupProvider::OpencodeGo,
    ]
    .into_iter()
    .find(|p| p.cheap_model() == model)
}

/// Move a default model nobody chose (the router alias, a local model, or a setup's cheap model
/// whose provider has no key) onto the cheap model of a provider that does. Returns the new model
/// when it changed. A model the owner picked is never touched.
pub fn follow_keys(config: &mut HqConfig, keyed: KeyedProviders) -> Option<&'static str> {
    if !keyed.any() {
        return None;
    }
    let current = config.default_model.as_str();
    let stock = current == ROUTER_DEFAULT_MODEL || current.starts_with("ollama/");
    let served = match cheap_model_provider(current) {
        Some(provider) => keyed.has(provider),
        None if stock => false,
        None => return None,
    };
    if served {
        return None;
    }
    let target = default_provider(keyed.openrouter, keyed.anthropic, keyed.google).cheap_model();
    config.default_model = target.to_string();
    Some(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_trimmed_and_junk_is_refused() {
        assert_eq!(clean_key("  sk-abc \n").as_deref(), Some("sk-abc"));
        for bad in [
            "",
            "   ",
            "two words",
            "a\tb",
            &"k".repeat(MAX_KEY_CHARS + 1),
        ] {
            assert!(clean_key(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn a_gifted_model_replaces_only_a_model_nobody_chose() {
        let mut config = HqConfig {
            default_model: ROUTER_DEFAULT_MODEL.into(),
            ..HqConfig::default()
        };
        start_on(
            &mut config,
            SetupProvider::Anthropic,
            Some("x/given".into()),
        );
        assert_eq!(config.default_model, "x/given");
        config.default_model = "ollama/qwen".into();
        start_on(&mut config, SetupProvider::Google, None);
        assert_eq!(config.default_model, CHEAP_GOOGLE_MODEL);
        config.default_model = "my/own".into();
        start_on(&mut config, SetupProvider::Google, Some("x/given".into()));
        assert_eq!(config.default_model, "my/own");
        // The phone seals keys under the names KeyedProviders reads.
        for p in [
            SetupProvider::OpenRouter,
            SetupProvider::Anthropic,
            SetupProvider::Google,
        ] {
            let keyed = KeyedProviders::of(&HqConfig::default(), |n| {
                (n == p.env_name()).then(|| "k".to_string())
            });
            assert!(keyed.has(p), "{p:?}");
        }
    }

    #[test]
    fn a_provider_name_round_trips_and_junk_is_refused() {
        for p in [
            SetupProvider::OpenRouter,
            SetupProvider::Anthropic,
            SetupProvider::Google,
        ] {
            assert_eq!(p.word().parse::<SetupProvider>(), Ok(p));
        }
        assert_eq!("OpenRouter".parse(), Ok(SetupProvider::OpenRouter));
        assert!("openai".parse::<SetupProvider>().is_err());
    }

    #[test]
    fn openrouter_wins_unless_a_direct_key_is_the_only_one() {
        assert_eq!(
            default_provider(true, true, true),
            SetupProvider::OpenRouter
        );
        assert_eq!(
            default_provider(false, true, true),
            SetupProvider::Anthropic
        );
        assert_eq!(default_provider(false, false, true), SetupProvider::Google);
        assert_eq!(
            default_provider(false, false, false),
            SetupProvider::OpenRouter
        );
    }

    #[test]
    fn set_key_fills_only_that_providers_field() {
        let mut c = HqConfig::default();
        SetupProvider::Anthropic.set_key(&mut c, "k".into());
        assert_eq!(c.anthropic_api_key.as_deref(), Some("k"));
        assert!(c.openrouter_api_key.is_none() && c.google_ai_api_key.is_none());
    }

    fn with_model(model: &str) -> HqConfig {
        HqConfig {
            default_model: model.to_string(),
            ..HqConfig::default()
        }
    }

    const ANTHROPIC_ONLY: KeyedProviders = KeyedProviders {
        openrouter: false,
        anthropic: true,
        google: false,
        opencode_go: false,
    };

    #[test]
    fn a_stock_default_follows_the_only_key() {
        for stock in ["relay", "ollama/qwen3:8b", CHEAP_OPENROUTER_MODEL] {
            let mut c = with_model(stock);
            assert_eq!(
                follow_keys(&mut c, ANTHROPIC_ONLY),
                Some(CHEAP_ANTHROPIC_MODEL)
            );
            assert_eq!(c.default_model, CHEAP_ANTHROPIC_MODEL, "{stock}");
        }
    }

    #[test]
    fn keys_are_found_in_the_config_or_the_environment() {
        let env = |n: &str| (n == "OPENROUTER_API_KEY").then(|| "sk-or-x".to_string());
        let keyed = KeyedProviders::of(&HqConfig::default(), env);
        assert!(keyed.openrouter && !keyed.anthropic && !keyed.google);
        let blank = |n: &str| (n == "GEMINI_API_KEY").then(|| "  ".to_string());
        assert_eq!(
            KeyedProviders::of(&HqConfig::default(), blank),
            KeyedProviders::default()
        );
        let mut c = HqConfig::default();
        SetupProvider::Anthropic.set_key(&mut c, "k".into());
        assert_eq!(KeyedProviders::of(&c, |_| None), ANTHROPIC_ONLY);
    }

    #[test]
    fn a_chosen_or_served_default_is_left_alone() {
        let mut chosen = with_model("anthropic/claude-opus-5.5");
        assert_eq!(follow_keys(&mut chosen, ANTHROPIC_ONLY), None);
        let mut served = with_model(CHEAP_ANTHROPIC_MODEL);
        assert_eq!(follow_keys(&mut served, ANTHROPIC_ONLY), None);
        let mut keyless = with_model("relay");
        assert_eq!(follow_keys(&mut keyless, KeyedProviders::default()), None);
        assert_eq!(keyless.default_model, "relay");
    }
}
