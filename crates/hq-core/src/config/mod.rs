mod advisor;
mod agent;
mod agent_host;
mod agent_routing;
mod autonomy;
mod backends;
mod backup;
mod bridge;
mod budgets;
mod charters;
mod chatgpt;
mod collaboration;
pub mod company;
mod context_fold;
mod copilot_long;
mod copilot_usage;
mod decisions;
mod disk_reserve;
mod disk_watchdog;
mod edge_apps;
mod edge_cache;
mod egress;
mod github_write;
mod governance;
mod harness;
mod host_update;
mod inbox;
mod instance;
mod intake;
mod live;
mod llm;
mod mcp_connector;
mod memory;
pub mod model_switch;
mod night_tests;
mod placement;
mod profile;
pub mod protected;
mod quota;
pub mod recovery;
mod relay;
mod reminders;
pub mod safe_write;
mod self_tools;
mod self_update;
mod set_key;
mod skills;
mod stack;
mod suite;
mod talk;
mod tasks;
mod tiny_models;
mod topics;
mod unsandboxed;
mod usage_ledger;
mod vault_watch;
mod web_push;

pub use advisor::{AdvisorConfig, MIN_INPUT_CHARS as ADVISOR_MIN_INPUT_CHARS};
pub use agent::*;
pub use agent_host::{
    AgentHostConfig, FailoverConfig, HOST_SOCKET_FILE, HarnessProfileConfig, HostTransport,
    KeepAwake, LOCAL_HOST, MAX_LAUNCH_BOUND_SECS, MIN_LAUNCH_BOUND_SECS, MergeConfig, NATIVE_HOST,
    PrePrReviewConfig, PublishConfig, QuotaCommandConfig, RemoteHostConfig, SandboxConfig,
    SandboxMode, SandboxProfile, SpawnLimitsConfig, TEAM_MAX_LIVE_CHILDREN_CEILING, TeamsConfig,
    desktop_terminals_dir, detect_overrides_dir, is_own_host, native_host_dir, valid_allow_domain,
};
pub use agent_routing::RoutingConfig;
pub use autonomy::AutonomyConfig;
pub use backends::{
    BACKENDS_SCHEMA_VERSION, BackendEntry, BackendKind, BackendsConfig, BackgroundScope,
    BackgroundWork, CHATGPT_API_BASE, KEEP_LOADED, LENT_OFF_FILE, Meter, SHARED_MODEL_ENDPOINT,
    SHARED_MODEL_KEY_ENV, SHARED_MODELS_FILE, SharedBackend, WireApi, lent_is_off,
    read_shared_backends, set_lent_off,
};
pub use backup::BackupConfig;
pub use bridge::{
    BridgeForward, BridgeServicesConfig, CheckedForward, CheckedService, DEFAULT_MODEL_SERVER,
    ForwardWhen, HUB_GATE_SERVICE, LimitedService, MAX_FOLLOWERS, MAX_SERVICE_NAME,
    SHARED_MODEL_SERVICE, ServiceEntry, ShareModel, TALK_MODEL_SERVICE, TALK_MODEL_SOCKET,
    TALK_SOCKET_SUFFIX, valid_service_name,
};
pub use budgets::{Budget, BudgetAction, BudgetPeriod, BudgetScope, BudgetsConfig};
pub use charters::{AllowanceConfig, ChartersConfig, PaceTo};
pub use chatgpt::{
    ChatgptConfig, SIGN_IN_FILES, chatgpt_active, holds_secrets_beside_config, is_sign_in_file_name,
};
pub use collaboration::*;
pub use company::{
    CompanyConfig, CompanyIdentity, ConnectorBinding, ListenerDef, company_by_id, expand_home,
};
pub use context_fold::ContextFoldConfig;
pub use copilot_long::{
    LONG_CONTEXT_FILE, long_context_on, long_context_path, read_long_context, set_long_context,
};
pub use copilot_usage::{CopilotUsageConfig, copilot_active, openrouter_key, openrouter_primary};
pub use decisions::{
    DecisionMode, DecisionRoute, DecisionSite, DecisionsConfig, SITE_MEMORY_TURN, SITE_NOTIFY_GATE,
    SITE_TASK_PLACEMENT,
};
pub use disk_reserve::DiskReserveConfig;
pub use disk_watchdog::DiskWatchdogConfig;
pub use edge_apps::{
    EdgeApp, EdgeAppSettings, EdgeAppsConfig, EdgeAppsSettings, MAX_APP_DOMAINS, MAX_APP_NAME,
    MAX_APPS, PHONE_APP_NAME, PHONE_DOOR_PORT, is_app_name,
};
pub use edge_cache::EdgeCacheConfig;
pub use egress::{
    Audience, EgressConfig, LOCAL as EGRESS_LOCAL, Recipient, Refusal, agent_audience,
    backend_recipient, model_audience, split_rule as split_egress_rule,
};
pub use github_write::GithubWriteConfig;
pub use governance::*;
pub use harness::*;
pub use host_update::{
    DEFAULT_CHANNEL as DEFAULT_UPDATE_CHANNEL, DEFAULT_REPO as DEFAULT_UPDATE_REPO,
    HostUpdateConfig,
};
pub use inbox::{FleetInboxConfig, HelperPolicy, InboxConfig};
pub use instance::*;
pub use intake::{IntakeAccount, IntakeConfig, parse_account as parse_intake_account};
pub use llm::*;
pub use mcp_connector::{
    ACME_DIRECTORY_LETSENCRYPT, ACME_DIRECTORY_LETSENCRYPT_STAGING, CONNECTOR_SCOPES,
    ConnectorSettings, ConnectorTlsConfig, ConnectorTlsSettings, DOOR_DIR, DOOR_SOCKET_FILE,
    DoorListen, DoorTarget, McpConnectorConfig,
};
pub use memory::*;
pub use night_tests::NightTestsConfig;
pub use placement::PlacementConfig;
pub use profile::{
    EgressItem, EnvLookup, LiteConfig, MOBILE_REMOVED_TOOL_CATEGORIES, MobileConfig, Profile,
    egress_report, enforce_lite, lite_violations, process_env,
};
pub use quota::QuotaConfig;
pub use relay::*;
pub use reminders::RemindersConfig;
pub use self_tools::{IDLE_DAYS, MAX_ENABLED, SelfToolConfig};
pub use self_update::SelfUpdateConfig;
pub use skills::{BuiltinSkillsConfig, SkillsConfig};
pub use stack::{Specialist, StackConfig};
pub use suite::{
    DASHBOARD_REFRESH_FORMATS, DASHBOARD_REFRESH_MAX_FILES, DASHBOARD_REFRESH_MAX_NOTES,
    DASHBOARD_REFRESH_MIN_MINUTES, DashboardRefreshConfig, RefreshFile, SuiteConfig,
};
pub use talk::TalkConfig;
pub use tasks::{
    ALL_TIERS, AutonomyGate, DEFAULT_LEASE_TTL_SECS, DEFAULT_STALE_AFTER_HOURS, LeaseMode,
    MAX_AUTO_ARCHIVE_DAYS, MIN_AUTO_ARCHIVE_DAYS, MIN_LEASE_TTL_SECS, ReleaseCheck, StalePassMode,
    TasksConfig, TidyConfig, VerificationConfig, VerificationMode,
};
pub use tiny_models::TinyModelsConfig;
pub use topics::{TopicRoute, TopicsConfig};
pub use unsandboxed::{MAX_HOURS as UNSANDBOXED_MAX_HOURS, UnsandboxedConfig};
pub use usage_ledger::UsageLedgerConfig;
pub use vault_watch::{VaultWatchConfig, VaultWatchMode};
pub use web_push::{PUSH_SERVICE_HOSTS, WebPushConfig};

use figment::{
    Figment,
    providers::{Env, Format, Serialized, Yaml},
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Shared helper used by multiple sub-modules via `use super::default_true`.
pub(crate) fn default_true() -> bool {
    true
}

impl std::fmt::Debug for HqConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        crate::redact::fmt_redacted(self, "HqConfig", f)
    }
}

impl std::fmt::Debug for RemoteMcpServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        crate::redact::fmt_redacted(self, "RemoteMcpServer", f)
    }
}

/// Top-level HQ configuration, loaded from config file + env vars.
/// `Debug` is hand-written so it never prints an API key or token.
#[derive(Clone, Serialize, Deserialize)]
pub struct HqConfig {
    /// Path to the vault directory
    pub vault_path: PathBuf,

    /// `full` (default), `lite` (the web app, tasks and vault only, with no outbound traffic
    /// you did not list, see `docs/HQ_LITE.md`) or `mobile` (an instance on a phone, see
    /// `docs/HQ_MOBILE.md`). Env: `HQ_PROFILE`.
    #[serde(default)]
    pub profile: Profile,

    /// Settings that apply only under `profile: lite`.
    #[serde(default)]
    pub lite: LiteConfig,

    /// Settings that apply only under `profile: mobile`.
    #[serde(default)]
    pub mobile: MobileConfig,

    /// OpenRouter API key
    pub openrouter_api_key: Option<String>,

    /// Anthropic API key (direct)
    pub anthropic_api_key: Option<String>,

    /// Google AI API key (direct)
    pub google_ai_api_key: Option<String>,

    /// Cerebras API key - free tier, ~1M tokens/day
    pub cerebras_api_key: Option<String>,

    /// Groq API key - free tier, ~500K tokens/day
    pub groq_api_key: Option<String>,

    /// DeepSeek API key - budget tier, ~$0.14/M input tokens
    pub deepseek_api_key: Option<String>,

    /// OpenAI API key - ChatGPT subscription or API pay
    pub openai_api_key: Option<String>,

    /// Kimi Code subscription API key (console-issued, prefixed `sk-kimi-`,
    /// billed against the kimi.com/code subscription quota rather than
    /// pay-per-token) — distinct from the legacy pay-per-token Moonshot
    /// platform key already read from `KIMI_API_KEY`.
    pub kimi_code_api_key: Option<String>,

    /// OpenCode Go subscription API key (billed against the opencode.ai Go
    /// subscription quota).
    pub opencode_go_api_key: Option<String>,

    /// Base URL of a self-hosted SearxNG instance (see
    /// `scripts/setup-searxng.sh`). Optional: when set it is tried before the
    /// built-in search engine. Unset by default, since `web_search` works
    /// without it.
    pub searxng_url: Option<String>,

    /// Built-in keyless meta-search (Google, DuckDuckGo, Brave, Wikipedia, Bing News,
    /// arXiv and others, queried in-process). On by default; set `false` to use only
    /// SearxNG and Brave.
    #[serde(default = "default_true")]
    pub web_search_native: bool,

    /// Name of a `remote_mcp` entry (another HQ) whose `web_search` answers when
    /// this machine's own engines are blocked, for example a server on a
    /// datacenter address using a peer on a home connection. Unset by default.
    #[serde(default)]
    pub web_search_peer: Option<String>,

    /// Name of a `remote_mcp` entry (another HQ) that `hq task` sends its verbs to
    /// instead of this machine's database, for a machine whose tasks live on a
    /// server. Unset by default.
    #[serde(default)]
    pub task_peer: Option<String>,

    /// Brave Search API key — paid `web_search` fallback used when SearxNG
    /// is unset or unreachable. https://api.search.brave.com
    pub brave_api_key: Option<String>,

    /// Default LLM model for agent tasks
    #[serde(default = "default_model")]
    pub default_model: String,

    /// When true, only local providers (Ollama) are loaded by the LLM router.
    /// Cloud providers (Cerebras, Groq, DeepSeek, etc.) are skipped even if API keys are set.
    /// Defaults to false: a fresh install with no local Ollama should route on whatever
    /// cloud keys are actually configured, not silently assume a local model is present.
    #[serde(default)]
    pub local_only: bool,

    /// WebSocket server port for web UI
    #[serde(default = "default_ws_port")]
    pub ws_port: u16,

    /// Max wall-clock seconds for a single chat turn (native session or external
    /// harness). Long agentic tasks need hours, not minutes; default is 6 hours.
    /// Turns can always be stopped early from the chat UI.
    #[serde(default = "default_chat_turn_timeout_secs")]
    pub chat_turn_timeout_secs: u64,

    /// Bind address for the web UI server. "127.0.0.1" = localhost only. Any
    /// non-loopback address (for example "0.0.0.0") needs `web_auth_token`,
    /// or the web server won't start; Tailscale serve works with 127.0.0.1.
    #[serde(default = "default_web_bind")]
    pub web_bind: String,

    /// Shared secret for `/ws` and `/api/*`. Required to bind `web_bind` to a
    /// non-loopback address; clients send it as `Authorization: Bearer`, and
    /// the chat socket uses a short-lived ticket minted with it. URL tokens are
    /// refused. Env: `HQ_WEB_AUTH_TOKEN`.
    #[serde(default)]
    pub web_auth_token: Option<String>,

    /// Browser origins (for example "https://hq.example.ts.net:8443") allowed to
    /// call the API and open the chat socket, besides the page's own origin
    /// (`Origin` matching `Host`). A page on another loopback port is not trusted
    /// unless it is listed here. Their hostnames are also accepted as the `Host` of an
    /// unauthenticated instance, which is what stops DNS rebinding.
    #[serde(default)]
    pub web_allowed_origins: Vec<String>,

    /// Directory holding the built PWA (`apps/hq-web/dist/client`), served for
    /// every non-API path. Unset: `web/dist` next to the vault. Env:
    /// `HQ_WEB_STATIC_DIR`.
    #[serde(default)]
    pub web_static_dir: Option<std::path::PathBuf>,

    /// Value for the `HTTP-Referer` header sent to OpenAI-compatible LLM
    /// endpoints (OpenRouter uses it for app attribution). Unset: the header is
    /// omitted. Env: `HQ_HTTP_REFERER`.
    #[serde(default)]
    pub http_referer: Option<String>,

    /// Relay configuration
    #[serde(default)]
    pub relay: RelayConfig,

    /// Agent configuration
    #[serde(default)]
    pub agent: AgentConfig,

    /// Daemon configuration
    #[serde(default)]
    pub daemon: DaemonConfig,

    /// Collaboration configuration (multi-agent bulletin board, curiosity engine)
    #[serde(default)]
    pub collaboration: CollaborationConfig,

    /// Dream engine configuration (tiered memory consolidation)
    #[serde(default)]
    pub dream: DreamConfig,

    /// Instance configuration (local vs cloud, feature flags)
    #[serde(default)]
    pub instance: InstanceConfig,

    /// LLM provider configurations (direct API access to DeepSeek, Novita, etc.)
    ///
    /// Legacy flat provider list. Superseded by [`backends`](Self::backends)
    /// (versioned primary + ordered fallback chain), but retained for backward
    /// compatibility and the adaptive-router legacy path.
    #[serde(default)]
    pub providers: Vec<ProviderConfig>,

    /// Versioned, provider-centric backend configuration: an explicit primary
    /// backend plus an ordered fallback chain over named backend entries.
    ///
    /// Defaults to empty; when unset, provider construction falls back to the
    /// legacy [`providers`](Self::providers) list and `*_api_key` fields.
    #[serde(default)]
    pub backends: BackendsConfig,

    /// Self-update lifecycle (branch + test + reinstall of HQ's own binary)
    #[serde(default)]
    pub self_update: SelfUpdateConfig,

    /// Testing the owner's projects by night, off until repositories are listed.
    #[serde(default)]
    pub night_tests: NightTestsConfig,

    /// A live spoken talk: whose quick model answers while no computer lends one.
    #[serde(default)]
    pub talk: TalkConfig,

    /// Disk/build-artifact threshold monitoring (ported from OpenClaw's
    /// disk-watchdog.sh)
    #[serde(default)]
    pub disk_watchdog: DiskWatchdogConfig,

    /// The safety reserve beside the database, freed when the disk runs low
    #[serde(default)]
    pub disk_reserve: DiskReserveConfig,

    /// Tiny shadow heads that measure replacing a cloud call (`hq tiny report`).
    #[serde(default)]
    pub tiny_models: TinyModelsConfig,

    /// Charters: one yes for a piece of work, with limits that follow lane allowances
    #[serde(default)]
    pub charters: ChartersConfig,

    /// Reminders the owner set: quiet hours for follow-ups and the limits on how many exist.
    #[serde(default)]
    pub reminders: RemindersConfig,

    /// Topics in the main chat. Off by default (`docs/TOPICS_CONTRACT.md`).
    #[serde(default)]
    pub topics: TopicsConfig,

    /// How quiet the Inbox is about helper sessions (`inbox.fleet`).
    #[serde(default)]
    pub inbox: InboxConfig,

    /// Scheduled encrypted backups of the vault and database. Off by default. See `docs/BACKUP.md`.
    #[serde(default)]
    pub backup: BackupConfig,

    /// Watches Notebooks/ so edits made outside HQ reach search in seconds.
    #[serde(default)]
    pub vault_watch: VaultWatchConfig,

    /// The HQ Suite's storage governor and budget.
    #[serde(default)]
    pub suite: SuiteConfig,

    /// How long chat threads keep their history: fold blocks over older messages instead of a
    /// hard cut. See `docs/plans/context-fold.md`.
    #[serde(default)]
    pub context_fold: ContextFoldConfig,

    /// Retention for the LLM spend ledger.
    #[serde(default)]
    pub usage_ledger: UsageLedgerConfig,

    /// The `hq-edge` repository cache (size cap, location).
    #[serde(default)]
    pub edge_cache: EdgeCacheConfig,

    /// The `hq_advise` tool: a second opinion from a different model family, mid-turn. Off by default.
    #[serde(default)]
    pub advisor: AdvisorConfig,

    /// Which model providers and outside agents may read which vault folders. Empty: no limits.
    #[serde(default)]
    pub egress: EgressConfig,

    /// Apps on this computer that the internet reaches through the owner's forwarder. Empty by
    /// default.
    #[serde(default)]
    pub edge_apps: EdgeAppsConfig,

    /// claude.ai custom connector over OAuth. Off by default.
    #[serde(default)]
    pub mcp_connector: McpConnectorConfig,

    /// Services this machine offers its paired devices over the bridge, and local ports that
    /// reach theirs. Empty by default.
    #[serde(default)]
    pub bridge: BridgeServicesConfig,

    /// Web Push notifications to the PWA. Off by default.
    #[serde(default)]
    pub web_push: WebPushConfig,

    /// Spending limits. Empty by default: nothing is enforced until the owner opts in.
    #[serde(default)]
    pub budgets: BudgetsConfig,
    /// Task system settings: work leases.
    #[serde(default)]
    pub tasks: TasksConfig,

    /// Copilot credit sampling for the burn-rate meter.
    #[serde(default)]
    pub copilot_usage: CopilotUsageConfig,

    /// Reading each lane's remaining allowance on the machine its agent runs on.
    #[serde(default)]
    pub quota: QuotaConfig,

    /// Budget configuration for LLM spending
    #[serde(default)]
    pub budget: BudgetConfig,

    /// Where coding-agent sessions run: the built-in host on this machine or on
    /// a paired one. (Configs written before the rename call this section by its
    /// old name; `config_yaml` upgrades that heading as the file is read.)
    #[serde(default)]
    pub agent_host: AgentHostConfig,

    /// The Agentic Stack: named general-purpose agents that pull the tasks
    /// assigned to them and run each as one bounded job in the host.
    #[serde(default)]
    pub stack: StackConfig,

    /// GitHub Copilot CLI (`gh copilot`) headless harness settings.
    #[serde(default)]
    pub github_copilot: GitHubCopilotConfig,

    /// The owner's ChatGPT plan ("Sign in with ChatGPT").
    #[serde(default)]
    pub chatgpt: ChatgptConfig,

    /// Governance configuration (autonomy thresholds + agent self-review).
    #[serde(default)]
    pub governance: GovernanceConfig,

    /// Remote MCP servers bridged into HQ's tool registry.
    #[serde(default)]
    pub remote_mcp: Vec<RemoteMcpServer>,

    /// Tools HQ made for itself that the owner approved (`hq_tools::my_tool`). Written only by the
    /// approved-card path.
    #[serde(default)]
    pub self_tools: Vec<SelfToolConfig>,

    /// Repositories the `github_write` tool may push `hq/` branches to (off when empty).
    #[serde(default)]
    pub github_write: GithubWriteConfig,

    /// The owner's choices about the skills HQ ships (`skills.builtin.off`).
    #[serde(default)]
    pub skills: SkillsConfig,

    /// Fast structured-decision model used to gate work before generative calls.
    #[serde(default)]
    pub decisions: DecisionsConfig,

    /// Company configurations for multi-tenant operation.
    #[serde(default)]
    pub companies: Vec<CompanyConfig>,

    /// Meetings and calendars read from the owner's Google accounts. Off until one is listed.
    #[serde(default)]
    pub intake: IntakeConfig,

    /// Fallback company_id when a request carries no company context.
    #[serde(default)]
    pub default_company: String,
}

/// A remote Streamable HTTP MCP server, exposed to agents as
/// `<name>_discover` and `<name>_call`.
///
/// ```yaml
/// remote_mcp:
///   - name: diagrams
///     url: https://example.com/api/mcp
///     api_key: "..."
/// ```
#[derive(Clone, Serialize, Deserialize)]
pub struct RemoteMcpServer {
    /// Tool-name prefix, e.g. `diagrams` gives `diagrams_discover`.
    pub name: String,
    pub url: String,
    /// Sent as `Authorization: Bearer <api_key>` when set. `lockbox:<name>` sends the item of that
    /// name from the Lockbox instead, so the key is not in this file.
    #[serde(default)]
    pub api_key: Option<String>,
    /// Keep the tools out of sessions not driven by a live user turn. On by
    /// default because a remote server's actions can have real-world effects.
    #[serde(default = "default_true")]
    pub live_user_turn_only: bool,
}

fn default_model() -> String {
    "relay".to_string()
}

fn default_ws_port() -> u16 {
    5678
}

fn default_chat_turn_timeout_secs() -> u64 {
    21_600
}

fn default_web_bind() -> String {
    "127.0.0.1".to_string()
}

/// Where `deploy/hq.service` keeps the VPS config and vault. A host pane
/// inherits the host service's environment, not the daemon's, so without this
/// fallback `hq chat` in a pane silently loads defaults with no backends.
const SERVER_CONFIG_PATH: &str = "/opt/hq/config.yaml";
const SERVER_VAULT_PATH: &str = "/opt/hq/.vault";

/// The platform an HQ build runs on, as far as the edition it can be is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Platform {
    NativeWindows,
    Android,
    Other,
}

impl Platform {
    fn current() -> Self {
        if cfg!(windows) {
            Self::NativeWindows
        } else if cfg!(target_os = "android") {
            Self::Android
        } else {
            Self::Other
        }
    }
}

/// The profile a config runs as. Native Windows builds have no coding-agent host, sandbox or
/// chat relay, so they are HQ Lite whatever the file says; Full HQ on Windows is WSL2. An
/// Android build has no shell sandbox backend, so a config left at the default (`full`) runs as
/// the phone edition; Full cannot be chosen there, and a config that asks for Lite keeps it.
fn effective_profile(configured: Profile, platform: Platform) -> Profile {
    match (platform, configured) {
        (Platform::NativeWindows, _) => Profile::Lite,
        (Platform::Android, Profile::Full) => Profile::Mobile,
        _ => configured,
    }
}

/// The `HQ_` variables. An empty HQ_VAULT_PATH (a script whose own variable was not set) counts as
/// not set: read as a path it is the folder HQ was started in, which would become a second vault.
fn env_layer() -> Env {
    let env = Env::prefixed("HQ_");
    let blank = std::env::var_os("HQ_VAULT_PATH").is_some_and(|v| v.is_empty());
    let env = if blank {
        env.ignore(&["vault_path"])
    } else {
        env
    };
    env.split("__")
}

fn home_vault_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".vault")
}

fn default_vault_path() -> PathBuf {
    home_vault_path()
}

/// The per-user path when it exists, else the server path when it exists,
/// else the per-user path (so a fresh machine still gets the usual default).
fn prefer_server_path(user_path: PathBuf, server_path: &std::path::Path) -> PathBuf {
    if !user_path.exists() && readable(server_path) {
        return server_path.to_path_buf();
    }
    user_path
}

/// Existing and openable by this user. A server file that exists but belongs to another account
/// (a CI runner or a second login on the VPS) must not replace the default: reading it would fail.
fn readable(path: &std::path::Path) -> bool {
    if path.is_dir() {
        std::fs::read_dir(path).is_ok()
    } else {
        std::fs::File::open(path).is_ok()
    }
}

/// An explicit path always wins; otherwise the server path only stands in for a missing per-user one.
fn read_path(explicit: Option<PathBuf>, user: PathBuf, server: &std::path::Path) -> PathBuf {
    explicit.unwrap_or_else(|| prefer_server_path(user, server))
}

impl Default for HqConfig {
    fn default() -> Self {
        Self {
            vault_path: default_vault_path(),
            openrouter_api_key: None,
            anthropic_api_key: None,
            google_ai_api_key: None,
            cerebras_api_key: None,
            groq_api_key: None,
            deepseek_api_key: None,
            openai_api_key: None,
            kimi_code_api_key: None,
            opencode_go_api_key: None,
            searxng_url: None,
            web_search_native: true,
            web_search_peer: None,
            task_peer: None,
            brave_api_key: None,
            default_model: default_model(),
            local_only: false,
            profile: Profile::default(),
            lite: LiteConfig::default(),
            mobile: MobileConfig::default(),
            ws_port: default_ws_port(),
            chat_turn_timeout_secs: default_chat_turn_timeout_secs(),
            web_bind: default_web_bind(),
            web_auth_token: None,
            web_allowed_origins: Vec::new(),
            web_static_dir: None,
            http_referer: None,
            relay: RelayConfig::default(),
            agent: AgentConfig::default(),
            daemon: DaemonConfig::default(),
            collaboration: CollaborationConfig::default(),
            dream: DreamConfig::default(),
            instance: InstanceConfig::default(),
            providers: Vec::new(),
            backends: BackendsConfig::default(),
            self_update: SelfUpdateConfig::default(),
            night_tests: NightTestsConfig::default(),
            talk: TalkConfig::default(),
            disk_watchdog: DiskWatchdogConfig::default(),
            disk_reserve: DiskReserveConfig::default(),
            tiny_models: TinyModelsConfig::default(),
            charters: ChartersConfig::default(),
            reminders: RemindersConfig::default(),
            topics: TopicsConfig::default(),
            inbox: InboxConfig::default(),
            backup: BackupConfig::default(),
            vault_watch: VaultWatchConfig::default(),
            suite: SuiteConfig::default(),
            context_fold: ContextFoldConfig::default(),
            usage_ledger: UsageLedgerConfig::default(),
            edge_cache: EdgeCacheConfig::default(),
            advisor: AdvisorConfig::default(),
            egress: EgressConfig::default(),
            edge_apps: EdgeAppsConfig::default(),
            mcp_connector: McpConnectorConfig::default(),
            web_push: WebPushConfig::default(),
            bridge: BridgeServicesConfig::default(),
            budgets: BudgetsConfig::default(),
            tasks: TasksConfig::default(),
            copilot_usage: CopilotUsageConfig::default(),
            quota: QuotaConfig::default(),
            agent_host: AgentHostConfig::default(),
            stack: StackConfig::default(),
            budget: BudgetConfig::default(),
            github_copilot: GitHubCopilotConfig::default(),
            chatgpt: ChatgptConfig::default(),
            governance: GovernanceConfig::default(),
            remote_mcp: Vec::new(),
            self_tools: Vec::new(),
            github_write: GithubWriteConfig::default(),
            skills: SkillsConfig::default(),
            decisions: DecisionsConfig::default(),
            companies: Vec::new(),
            intake: IntakeConfig::default(),
            default_company: String::new(),
        }
    }
}

/// Bare shape used to read `instance.instance_type` from the user's own
/// config sources only (file + env), before any compiled struct defaults
/// are in the mix. `HqConfig::load()`'s real Figment chain seeds its base
/// layer from `HqConfig::default()`, which already populates every
/// `instance.features.*` key — so by the time that chain is merged, there
/// is no way to tell "the user never mentioned `features`" from "the user
/// explicitly kept every feature at its `Local` default". Probing the raw
/// sources first is what lets `load()` pick the right base
/// (`InstanceFeatures::cloud()` vs `::default()`) before that ambiguity is
/// introduced.
#[derive(Debug, Default, Deserialize)]
struct InstanceTypeProbe {
    #[serde(default)]
    instance: InstanceTypeProbeInner,
}

#[derive(Debug, Default, Deserialize)]
struct InstanceTypeProbeInner {
    #[serde(default)]
    instance_type: InstanceType,
}

static HTTP_REFERER: std::sync::RwLock<Option<String>> = std::sync::RwLock::new(None);

fn set_http_referer(value: Option<String>) {
    let value = value
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    if let Ok(mut slot) = HTTP_REFERER.write() {
        *slot = value;
    }
}

/// The configured `HTTP-Referer` for LLM requests, as of the last config load.
/// `None` means the header must be omitted.
pub fn http_referer() -> Option<String> {
    HTTP_REFERER.read().ok().and_then(|slot| slot.clone())
}

/// How configs written before the rename headed the agent-host section.
const OLD_AGENT_HOST_HEADING: &str = "herdr:";

/// Top-level sections that a command reads straight from the file instead of through
/// `HqConfig` (the `hq-edge` crate owns `edge:`, so `hq` can run on a machine that only
/// forwards). They are valid keys, not typos.
const SECTIONS_READ_BY_OTHER_COMMANDS: &[&str] = &["edge"];

/// `HqConfig::default()`'s serialized top-level keys, computed once: the set cannot change while
/// the process runs, and serializing the whole default config on every load was wasted work.
fn known_top_level_keys() -> Option<&'static serde_yaml::Mapping> {
    static KNOWN: std::sync::OnceLock<Option<serde_yaml::Mapping>> = std::sync::OnceLock::new();
    KNOWN
        .get_or_init(|| match serde_yaml::to_value(HqConfig::default()) {
            Ok(serde_yaml::Value::Mapping(keys)) => Some(keys),
            _ => None,
        })
        .as_ref()
}

/// The top-level keys of a config.yaml that no `HqConfig` field and no other command claims.
/// Compares against `HqConfig::default()`'s own serialized field set rather than a hand-maintained
/// list, so it can't drift from the struct.
fn unrecognized_top_level_keys(raw_yaml: &str) -> Vec<String> {
    let Ok(serde_yaml::Value::Mapping(user_keys)) = serde_yaml::from_str(raw_yaml) else {
        return Vec::new();
    };
    let Some(known_keys) = known_top_level_keys() else {
        return Vec::new();
    };
    user_keys
        .keys()
        .filter(|key| {
            let name = key.as_str();
            let old_heading = name == Some(OLD_AGENT_HOST_HEADING.trim_end_matches(':'));
            let elsewhere = name.is_some_and(|n| SECTIONS_READ_BY_OTHER_COMMANDS.contains(&n));
            !known_keys.contains_key(*key) && !old_heading && !elsewhere
        })
        .map(|key| key.as_str().unwrap_or("?").to_owned())
        .collect()
}

/// The config file as a figment layer, with the agent-host section's old heading
/// renamed when the file still uses it (figment's alias handling cannot cope with
/// a defaults layer that already holds the new name). The file on disk is not
/// touched. None when there is no readable file.
fn config_yaml(text: &str) -> figment::providers::Data<Yaml> {
    const OLD: &str = OLD_AGENT_HOST_HEADING;
    const NEW: &str = "agent_host:";
    let cleaned = topics::without_frozen_old_defaults(text);
    let text = cleaned.as_ref();
    let has = |key: &str| text.lines().any(|l| l.starts_with(key));
    if has(OLD) && !has(NEW) {
        let upgraded: String = text
            .split_inclusive('\n')
            .map(|l| {
                if l.starts_with(OLD) {
                    l.replacen(OLD, NEW, 1)
                } else {
                    l.to_string()
                }
            })
            .collect();
        return Yaml::string(&upgraded);
    }
    Yaml::string(text)
}

impl HqConfig {
    /// Load config from: defaults → config file → env vars. A machine with no
    /// per-user vault but the server's falls back to the server vault, as it
    /// does for the config file; `Default` and `load_from_path` do not, so
    /// tests do not depend on what is installed under `/opt/hq`.
    pub fn load() -> anyhow::Result<Self> {
        let mut config = Self::load_from_path(&Self::config_read_path())?;
        let home_vault = home_vault_path();
        if config.vault_path == home_vault {
            config.vault_path =
                prefer_server_path(home_vault, std::path::Path::new(SERVER_VAULT_PATH));
        }
        config.follow_phone_keys(|name| std::env::var(name).ok());
        // The bash sandbox and the secret classifier read these per command.
        protected::register(protected::ProtectedFiles::from_config(&config));
        Ok(config)
    }

    /// On a phone the app seals keys in the Android Keystore and hands them to HQ as environment
    /// variables; it never writes config.yaml, so setup's move of a stock default onto the key's
    /// cheap model never happens there. Do it in memory, by the rule `hq env` and web setup use,
    /// so a phone with only an OpenRouter key does not ask for the `relay` alias. A model the owner
    /// picked is left alone, and nothing is written back.
    fn follow_phone_keys(&mut self, env: impl Fn(&str) -> Option<String>) {
        if !self.profile.is_mobile() {
            return;
        }
        let keyed = crate::setup_provider::KeyedProviders::of(self, env);
        crate::setup_provider::follow_keys(self, keyed);
    }

    /// The defaults → config-file layers of the merge chain, without the
    /// final env-var layer, over the file's text (`None` when there is no file). Shared by
    /// `load_from_path()`, which adds env on top, and `save_patch_to_path()`, which doesn't, so
    /// an env-supplied secret never gets written back into the YAML file.
    fn file_layer_figment(text: Option<&str>) -> Figment {
        let mut probe = Figment::new();
        if let Some(layer) = text.map(config_yaml) {
            probe = probe.merge(layer);
        }
        probe = probe.merge(Env::prefixed("HQ_").split("__"));
        let instance_type = probe
            .extract::<InstanceTypeProbe>()
            .map(|p| p.instance.instance_type)
            .unwrap_or_default();

        let mut base = HqConfig::default();
        base.instance.instance_type = instance_type.clone();
        base.instance.features = match instance_type {
            InstanceType::Cloud => InstanceFeatures::cloud(),
            InstanceType::Local => InstanceFeatures::default(),
        };

        let mut figment = Figment::from(Serialized::defaults(base));
        if let Some(layer) = text.map(config_yaml) {
            figment = figment.merge(layer);
        }
        figment
    }

    /// Whether any LLM provider key is available, from the config or from the conventional
    /// provider environment variables the router also reads at runtime. Display and
    /// diagnostics only: environment keys are never written back into `config.yaml`.
    pub fn has_llm_key(&self) -> bool {
        self.has_llm_key_with(|name| std::env::var(name).ok())
    }

    /// Whether HQ has a model to talk to: a provider key (`has_llm_key`) or an enabled backend
    /// chain (Ollama on this machine, a model a paired computer lends, an OpenAI-compatible
    /// server), which needs no key in these fields. Use this to ask "can HQ answer", and
    /// `has_llm_key` only for "is a key stored or exported".
    pub fn has_model(&self) -> bool {
        self.has_llm_key()
            || (self.backends.is_configured() && self.backends.backends.iter().any(|b| b.enabled))
    }

    fn has_llm_key_with(&self, env: impl Fn(&str) -> Option<String>) -> bool {
        let set = |k: &Option<String>| k.as_deref().is_some_and(|k| !k.trim().is_empty());
        let from_env = |names: &[&str]| {
            names
                .iter()
                .any(|n| env(n).is_some_and(|v| !v.trim().is_empty()))
        };
        set(&self.openrouter_api_key)
            || set(&self.anthropic_api_key)
            || set(&self.google_ai_api_key)
            || set(&self.opencode_go_api_key)
            || !self.providers.is_empty()
            || from_env(&[
                "OPENROUTER_API_KEY",
                "ANTHROPIC_API_KEY",
                "GOOGLE_AI_API_KEY",
                "GEMINI_API_KEY",
                "OPENCODE_GO_API_KEY",
            ])
    }

    /// The guts of `load()`, parameterized on the config file path so it's
    /// testable without touching `HQ_CONFIG_PATH`/`~/.hq/config.yaml`.
    pub fn load_from_path(config_path: &std::path::Path) -> anyhow::Result<Self> {
        let text = safe_write::read_config_text(config_path)?;
        let figment = Self::file_layer_figment(text.as_deref())
            // HQ_VAULT_PATH, HQ_OPENROUTER_API_KEY, HQ_RELAY__DISCORD_TOKEN, etc.
            // `.split("__")` maps a double underscore to nesting, so secrets on
            // nested config sections (relay/remote_mcp) can be
            // set via env instead of committed-shaped plaintext YAML.
            .merge(env_layer());

        let mut config: HqConfig = figment.extract()?;
        if config.vault_path.as_os_str().is_empty() {
            config.vault_path = default_vault_path();
        }
        config.profile = effective_profile(config.profile, Platform::current());
        set_http_referer(config.http_referer.clone());
        if let Some(raw) = text.as_deref() {
            Self::warn_unrecognized_top_level_keys(config_path, raw);
        }
        Ok(config)
    }

    /// Figment silently ignores config.yaml keys that don't match any
    /// `HqConfig` field (e.g. a stray `get: "clickup"` typo found in a real
    /// deployment) — this doesn't block loading, but logs a warning so a
    /// typo doesn't go unnoticed. Compares against `HqConfig::default()`'s
    /// own serialized field set rather than a hand-maintained list, so it
    /// can't drift from the struct.
    fn warn_unrecognized_top_level_keys(config_path: &std::path::Path, raw: &str) {
        for key in unrecognized_top_level_keys(raw) {
            tracing::warn!(
                key,
                path = %config_path.display(),
                "config.yaml has an unrecognized top-level key (ignored — likely a typo)"
            );
        }
    }

    /// When any cloud API key is present, turn off `local_only` (so the
    /// router actually uses the key instead of assuming a local Ollama
    /// instance) and bump `default_model` off a stale `ollama/*` tag onto
    /// the generic `"relay"` router alias. Shared by `hq onboard` and
    /// `hq env` so entering a cloud key behaves identically from either
    /// command.
    pub fn apply_cloud_key_flip(&mut self, has_any_cloud_key: bool) {
        if has_any_cloud_key {
            self.local_only = false;
            if self.default_model.starts_with("ollama/") {
                self.default_model = "relay".to_string();
            }
        }
    }

    /// Apply `patch` to the config-file's own layer (defaults + whatever is
    /// actually written in the file — deliberately *not* the env-merged
    /// config a running process is using) and write the result back,
    /// creating the parent directory if needed.
    ///
    /// Writing the whole typed struct (rather than hand-building a YAML
    /// string field by field) round-trips every section —
    /// relay/remote_mcp/companies/etc. — instead of silently dropping
    /// whatever a partial writer didn't know about. Rebuilding from the
    /// file layer rather than `HqConfig::load()`'s env-merged result is
    /// what keeps this from writing an env-supplied secret
    /// (`HQ_DEEPSEEK_API_KEY`, `HQ_RELAY__DISCORD_TOKEN`, ...) into the
    /// plaintext file — the whole point of setting it via env in the first
    /// place.
    pub fn save_patch(patch: impl FnOnce(&mut HqConfig)) -> anyhow::Result<HqConfig> {
        Self::save_patch_to_path(&Self::config_file_path(), patch)
    }

    /// The guts of `save_patch()`, parameterized on the config file path so
    /// it's testable without touching `HQ_CONFIG_PATH`/`~/.hq/config.yaml`.
    pub fn save_patch_to_path(
        config_path: &std::path::Path,
        patch: impl FnOnce(&mut HqConfig),
    ) -> anyhow::Result<HqConfig> {
        let (text, _held) = safe_write::open_for_edit(config_path)?;
        let mut updated: HqConfig = Self::file_layer_figment(Some(&text)).extract()?;
        patch(&mut updated);
        let mut doc = serde_yaml::to_value(&updated)?;
        topics::drop_default_values(&mut doc);
        let yaml = serde_yaml::to_string(&doc)?;
        safe_write::write_config_text(config_path, &yaml)?;
        Ok(updated)
    }

    /// The origin login links point at: the first non-blank `web_allowed_origins` entry,
    /// without a trailing slash.
    pub fn web_login_origin(&self) -> Option<&str> {
        self.web_allowed_origins
            .iter()
            .map(|o| o.trim().trim_end_matches('/'))
            .find(|o| !o.is_empty())
    }

    /// A web login link for `token`, `<web_login_origin>/vault#token=<token>`, the shape
    /// `hq-join --print-link` prints. `None` without an origin or with a blank token.
    pub fn web_login_link(&self, token: &str) -> Option<String> {
        let token = Some(token.trim()).filter(|t| !t.is_empty())?;
        Some(format!("{}/vault#token={token}", self.web_login_origin()?))
    }

    /// The login link that carries a one-time code instead of a token,
    /// `<web_login_origin>/vault#code=<code>`, the shape the sign-in QR code has.
    pub fn web_code_link(&self, code: &str) -> Option<String> {
        Some(format!("{}/vault#code={code}", self.web_login_origin()?))
    }

    /// Path every writer (`save_patch`, `set_key`, `hq config`, onboarding)
    /// uses: `HQ_CONFIG_PATH`, else `~/.hq/config.yaml`. Never the server
    /// fallback, so a shell on a server cannot silently edit the daemon's config.
    pub fn config_file_path() -> PathBuf {
        Self::explicit_config_path().unwrap_or_else(|| Self::hq_dir().join("config.yaml"))
    }

    /// The path `HQ_CONFIG_PATH` names. Set but empty counts as not set, as for the vault path.
    pub(crate) fn explicit_config_path() -> Option<PathBuf> {
        std::env::var_os("HQ_CONFIG_PATH")
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
    }

    /// Path `load()` reads: as `config_file_path`, except that with no explicit
    /// path and no per-user file the VPS deploy path `/opt/hq/config.yaml` is
    /// used when it exists (a host pane inherits no `HQ_CONFIG_PATH`).
    /// Readers that must see the file in force (doctor, the secret-file
    /// guard) use this; writers must not.
    pub fn config_read_path() -> PathBuf {
        read_path(
            Self::explicit_config_path(),
            Self::hq_dir().join("config.yaml"),
            std::path::Path::new(SERVER_CONFIG_PATH),
        )
    }

    /// The backends turns run on: `backends` with the models paired machines lend this hub in
    /// front (the hub's bridge keeps them in `~/.hq/bridge/shared-models.json`). Every builder of
    /// a chain reads this; nothing saves it, so a lent model never lands in `config.yaml`.
    pub fn backends_in_force(&self) -> BackendsConfig {
        self.backends.with_shared(&self.lent_models())
    }

    /// The hub's bridge directory, where the lent models and the owner's choice about them live.
    pub fn bridge_dir() -> PathBuf {
        Self::hq_dir().join("bridge")
    }

    /// The models machines lend this hub, unless the owner picked another model over them.
    pub fn lent_models(&self) -> Vec<backends::SharedBackend> {
        let dir = Self::bridge_dir();
        if backends::lent_is_off(&dir) {
            return Vec::new();
        }
        backends::read_shared_backends(&dir.join(backends::SHARED_MODELS_FILE))
    }

    /// The lent model turns run on first right now, if any: the one in front of the chain.
    pub fn lent_in_front(&self) -> Option<backends::SharedBackend> {
        let lent = self.lent_models();
        let forced = self.backends.with_shared(&lent);
        let first = forced.backend(&forced.primary)?;
        lent.into_iter()
            .find(|l| first.unix_socket.as_deref() == Some(l.socket.as_path()))
    }

    /// Where a standby keeps its live copy of the hub: beside the config file, which on a phone is
    /// not under `~/.hq`.
    pub fn standby_copy_dir() -> PathBuf {
        Self::config_file_path().with_file_name("standby-copy")
    }

    /// HQ data directory: ~/.hq/
    pub fn hq_dir() -> PathBuf {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".hq")
    }

    /// `remote_mcp` plus the `extra` entries (the hubs pairing set up), configured entries first.
    /// A configured entry wins a name clash, so a hand-written setup keeps working. This is the
    /// one merge every reader of remote servers goes through (`hq_db::bridge_setup::resolve_remote_mcp`).
    pub fn remote_mcp_with(&self, extra: Vec<RemoteMcpServer>) -> Vec<RemoteMcpServer> {
        let mut all = self.remote_mcp.clone();
        for server in extra {
            if !all.iter().any(|s| s.name == server.name) {
                all.push(server);
            }
        }
        all
    }

    /// The entry among already resolved `remotes` that `web_search_peer` names,
    /// if both exist.
    pub fn web_search_peer_in<'a>(
        &self,
        remotes: &'a [RemoteMcpServer],
    ) -> Option<&'a RemoteMcpServer> {
        let name = self.web_search_peer.as_deref()?;
        remotes.iter().find(|s| s.name == name)
    }

    /// The `remote_mcp` entry `task_peer` names. An error when `task_peer` names
    /// no entry, so `hq task` never falls back to a local database unnoticed.
    pub fn task_peer_server(&self) -> Result<Option<&RemoteMcpServer>, String> {
        self.task_peer_in(&self.remote_mcp)
    }

    /// [`Self::task_peer_server`] among already resolved `remotes`.
    pub fn task_peer_in<'a>(
        &self,
        remotes: &'a [RemoteMcpServer],
    ) -> Result<Option<&'a RemoteMcpServer>, String> {
        let Some(name) = self.task_peer.as_deref() else {
            return Ok(None);
        };
        remotes
            .iter()
            .find(|s| s.name == name)
            .map(Some)
            .ok_or_else(|| {
                format!("task_peer names `{name}`, but no remote_mcp entry has that name")
            })
    }

    /// Installed binary path. Checks `HQ_BIN_PATH` first, falls back to the
    /// macOS install convention (`/usr/local/bin/hq`) — override this on Linux
    /// installs where that path isn't the norm.
    pub fn bin_path() -> PathBuf {
        std::env::var("HQ_BIN_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/usr/local/bin/hq"))
    }

    /// Path to the SQLite database
    pub fn db_path(&self) -> PathBuf {
        self.vault_path.join("_data").join("vault.db")
    }

    pub fn company_by_id(&self, id: &str) -> Option<&CompanyConfig> {
        company_by_id(&self.companies, id)
    }

    pub fn default_company_config(&self) -> Option<&CompanyConfig> {
        if !self.default_company.is_empty() {
            self.company_by_id(&self.default_company)
        } else {
            self.companies.first()
        }
    }
}

/// Resolve the model a fresh session will actually start on.
///
/// The backends chain is the source of truth: when configured, the primary
/// backend's model drives turns (e.g. copilot → `claude-sonnet-5`), so callers
/// must lead with it, never the legacy `default_model`, which only applies
/// when no chain exists. Order: chain primary model → explicit `relay.model`
/// override → `default_model`.
///
/// Shared by hq-relay's session-reset banner and hq-agent's `SessionConfig`
/// resolution so both surfaces agree on what a session actually runs on.
pub fn resolve_session_model(config: &HqConfig) -> String {
    if config.backends.is_configured()
        && let Some(entry) = config.backends.backend(&config.backends.primary)
        && let Some(m) = entry
            .model
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
    {
        return m.to_string();
    }
    config
        .relay
        .model
        .clone()
        .filter(|m| !m.trim().is_empty() && m.trim() != "relay")
        .unwrap_or_else(|| config.default_model.clone())
}

/// Provider names for the endpoint hosts HQ knows; anything else shows its host.
const PROVIDER_HOSTS: &[(&str, &str)] = &[
    ("openrouter.ai", "OpenRouter"),
    ("githubcopilot.com", "GitHub Copilot"),
    ("deepseek.com", "DeepSeek"),
    ("anthropic.com", "Anthropic"),
    ("kimi.com", "Kimi"),
];

/// Whose service a backend is, as the owner knows it.
pub fn provider_label(entry: &BackendEntry) -> String {
    if entry.kind == BackendKind::ChatgptPlan {
        return "ChatGPT".to_string();
    }
    let endpoint = entry
        .endpoint
        .clone()
        .or_else(|| entry.kind.default_endpoint().map(str::to_string))
        .unwrap_or_default();
    let host = endpoint
        .split("://")
        .last()
        .unwrap_or_default()
        .split('/')
        .next()
        .unwrap_or_default();
    PROVIDER_HOSTS
        .iter()
        .find(|(h, _)| host == *h || host.ends_with(&format!(".{h}")))
        .map(|(_, name)| (*name).to_string())
        .unwrap_or_else(|| {
            if host.is_empty() {
                entry.name.clone()
            } else {
                host.to_string()
            }
        })
}

/// What an agent is told about its own model, so it never has to guess or quote
/// a config default. Shared by the relay and the session builder.
pub fn runtime_identity_block(config: &HqConfig) -> String {
    format!(
        "You are running on {}. State this plainly when asked which model or provider you are; \
         never say you cannot tell, and never name a model from a config file or memory note instead.",
        runtime_identity(config)
    )
}

/// One sentence telling an agent which model and provider it is running on,
/// from the same chain `resolve_session_model` reads, so the two never differ.
pub fn runtime_identity(config: &HqConfig) -> String {
    // The chain in force: a model a paired machine lends comes first while it is listed.
    let backends = config.backends_in_force();
    let primary = backends
        .is_configured()
        .then(|| backends.backend(&backends.primary))
        .flatten();
    let Some(primary) = primary else {
        return format!("`{}`", resolve_session_model(config));
    };
    let model = primary
        .model
        .clone()
        .unwrap_or_else(|| resolve_session_model(config));
    let mut line = format!(
        "`{model}` through {} (backend `{}`)",
        provider_label(primary),
        primary.name
    );
    let fallbacks: Vec<String> = backends
        .fallbacks
        .iter()
        .filter_map(|n| backends.backend(n))
        .map(|b| {
            format!(
                "`{}` through {}",
                b.model.as_deref().unwrap_or(&b.name),
                provider_label(b)
            )
        })
        .collect();
    if !fallbacks.is_empty() {
        line.push_str(&format!(
            "; if that backend fails, a turn is answered by {}",
            fallbacks.join(", then ")
        ));
    }
    line
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod effective_profile_tests {
    use super::*;

    #[test]
    fn native_windows_is_always_lite_and_other_platforms_keep_their_setting() {
        for configured in [Profile::Full, Profile::Lite, Profile::Mobile] {
            assert_eq!(
                effective_profile(configured, Platform::NativeWindows),
                Profile::Lite
            );
        }
        assert_eq!(
            effective_profile(Profile::Full, Platform::Other),
            Profile::Full
        );
        assert_eq!(
            effective_profile(Profile::Lite, Platform::Other),
            Profile::Lite
        );
        assert_eq!(
            effective_profile(Profile::Mobile, Platform::Other),
            Profile::Mobile
        );
    }

    #[test]
    fn android_runs_a_default_config_as_the_phone_edition_and_honours_lite() {
        assert_eq!(
            effective_profile(Profile::Full, Platform::Android),
            Profile::Mobile
        );
        assert_eq!(
            effective_profile(Profile::Mobile, Platform::Android),
            Profile::Mobile
        );
        assert_eq!(
            effective_profile(Profile::Lite, Platform::Android),
            Profile::Lite
        );
    }
    /// The guard for retiring the editions: whatever replaces `profile`, a phone left at its
    /// defaults must still save data and send the slim prompt. Rewrite the setup of this test when
    /// the editions go, never its assertions.
    #[test]
    fn a_phone_at_its_defaults_saves_data_and_sends_the_slim_prompt() {
        let phone = HqConfig {
            profile: effective_profile(HqConfig::default().profile, Platform::Android),
            ..HqConfig::default()
        };
        assert!(phone.saves_data());
        assert!(phone.sends_slim_prompt());
        assert!(!phone.reviews_skills_in_background());
        let remote_embedder = phone.daemon.embedding_provider != EmbeddingProvider::Local;
        assert_eq!(phone.embeds_notes(), !remote_embedder);

        let server = HqConfig::default();
        assert!(!server.saves_data());
        assert!(!server.sends_slim_prompt());
    }
}
