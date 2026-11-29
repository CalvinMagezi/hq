# WS2: deployment packs, implementation plan

> Planning note written against `main` at `9bfef8ef`. Check every path and line before relying on it; nothing here is built unless the code says so.

All paths are relative to the HQ repo root. Every `file:line` was checked against the tree on 2026-11-29. Example names used below (`example-field`, "Example Field") are placeholders.

## Goal

One data-only package, a pack, changes HQ's look (brand tokens, light or dark), words (string overrides, app name), tools and skills (narrowing only), a small set of defaults, and the order of first-run steps, for one vertical. Verticals install a pack instead of forking the code. With no pack, HQ behaves and builds exactly as today.

## Shape of the design (shortest path)

- A pack is **a directory holding exactly one file, `pack.yaml`**. Nothing else is allowed in it: no scripts, no images, no skill bodies, no sub-folders. That makes "data only" checkable.
- A new leaf crate **`hq-pack`** owns the manifest types and the validator. It depends only on `serde`, `serde_yaml`, `serde_json`, `thiserror` and `libc` (unix `O_NOFOLLOW`), never on `hq-core`, so it builds alone.
- The owner turns a pack on with one config key, `pack: /abs/path/to/dir` (env `HQ_PACK`). No key, no pack, no change.
- `HqConfig::load` reads and validates the pack once at start. A pack that fails validation stops HQ with the validator's message (the owner opted in explicitly; failing closed is safer than half-applying).
- Pack defaults are a figment layer **between the built-in defaults and the owner's `config.yaml`**, so the owner always wins and `save_patch` never writes pack values into the owner's file.
- Tools and skills: a pack can only **keep a subset** of what the stock build already offers. It can never add or switch on anything.
- Look and words reach the apps at run time through one signed-in route, `GET /api/pack` (204 when no pack). The web app and the Android app apply it and cache the last answer per device. No web bundle or APK has to be rebuilt per vertical, and no generated strings file is touched.

## Manifest (schema 1)

```yaml
schema: 1
name: example-field          # [a-z0-9-]{1,40}
version: 1.0.0               # [0-9A-Za-z.+-]{1,20}
brand:
  app_name: Example Field    # 1..40 chars, no control chars, no "://"
  mode: light                # dark (default) | light
  tokens:                    # every token optional; unset ones take the mode's stock value
    surface_000: "#F9F9F9"
    ink: "#000000"
    accent: "#006B1A"
strings:                     # keys must exist in apps/strings/en.yaml
  document_title: "{place} · Example Field"
  state_connected: "Connected to Example Field"
tools:
  categories: [tasks, vault, search]   # keep only these categories (omit = keep all)
skills:
  builtin: [hq-tasks]                  # keep only these built-ins (omit = keep all)
defaults:                              # dotted keys from the allowlist only
  default_model: relay
  mobile.data_saver: true
first_run: [chat, notifications]       # order and subset of the web's Get started ids
```

Every struct is `#[serde(deny_unknown_fields)]`, so an unknown key at any depth is refused.

### Token set

Semantic names, mapped onto the names both apps already share (web `--surface-000` in `apps/hq-web/src/styles/aligned-ui.css:16-41`, Android fields in `apps/android/app/src/main/kotlin/example/hq/spike/ui/theme/HqTheme.kt:16-36`):

| Pack token | Web CSS variables | Android field |
|---|---|---|
| `surface_000` / `surface_100` / `surface_200` | `--surface-000/100/200` | `Surface000/100/200` |
| `ink`, `ink_muted` | `--ink`, `--ink-muted` | `Ink`, `InkMuted` |
| `line`, `hairline` | `--line`, `--hairline` | `Line`, `Hairline` |
| `accent` | `--brand-green`, `--action-border`, `--text-green` | `BrandGreen` |
| `on_accent` | `--on-green` | `OnGreen` |
| `link` | `--brand-blue`, `--text-blue`, `--focus-ring` | `BrandBlue` |
| `danger`, `danger_hover`, `on_danger` | `--danger`, `--danger-hover` | `Danger`, `DangerText`, `DangerHover`, `OnDanger` |
| `warn` | `--warn` | `Amber` |
| `mark_ground` | `--mark-ground` | `LauncherGround` |

Stock light values come from the existing light block, `aligned-ui.css:44-47`; stock dark values are today's `:root` and `HqTheme.kt:16-36`. `BrandIndigo` and `UndoBlue` stay fixed.

## Done when (named tests)

**With no pack, Android and web are unchanged**
- `hq-core` `config::pack::tests::no_pack_key_loads_the_stock_config`: `load_from_path` on a file without `pack:` gives `loaded_pack == None`, and `serde_json::to_value` of the result equals today's.
- `hq-core` `config::pack::tests::save_patch_never_writes_pack_values`: with a pack setting `default_model`, `save_patch_to_path` writes a file with no `default_model` change and no `loaded_pack`.
- `hq-web` `pack_api::tests::no_pack_answers_204`.
- Web `apps/hq-web/src/lib/pack.test.ts`: `no pack sets no css variable and no data-theme`, `t returns the catalogue text when no override is set`.
- Android `app/src/test/.../ui/theme/PackPaletteTest.kt`: `stockDarkPaletteMatchesShippedValues` (every field equals the literal it replaces).
- CI's existing `bun scripts/strings/build.ts --check` passes, and no PR in this workstream changes `en.gen.ts` or `strings_catalogue.xml`.

**A light palette and another app name render correctly**
- Fixture `crates/hq-pack/tests/fixtures/light-example/pack.yaml` (mode light, app name "Example Field", overrides for `document_title` and `state_connected`).
- `hq-pack` `tests::light_example_validates_and_resolves_every_token` (unset tokens take the light stock values).
- `hq-web` `pack_api::tests::serves_the_view_and_nothing_else` (body keys are exactly `name, version, app_name, mode, tokens, strings, first_run`).
- Web `pack.test.ts`: `light pack sets data-theme light and its css variables`, `document title uses the pack override`, `print restores the pack mode, not stock dark`, `removing the pack restores stock` (a 204 after a cached pack clears it).
- Android `PackPaletteTest.lightPackPicksLightScheme` and `PackStringsTest.namedPlaceholdersMapToTheBaseOrder`, `PackStringsTest.overrideWinsAndUnknownIdFallsBack`.

**A pack that carries anything but data is refused** (all in `crates/hq-pack/tests/refuse.rs`, each asserts the specific `Problem` variant)
- `refuses_an_extra_file`, `refuses_a_hidden_file`, `refuses_a_subdirectory`, `refuses_a_symlinked_manifest`, `refuses_a_symlinked_pack_dir`, `refuses_a_world_writable_manifest` (unix), `refuses_a_manifest_over_256_kib`, `refuses_non_utf8`.
- `refuses_unknown_top_level_key`, `refuses_unknown_nested_key` (inside `brand.tokens`), `refuses_a_yaml_tag` (`!!binary`, `!custom`), `refuses_an_alias_bomb`, `refuses_wrong_schema`.
- `refuses_a_non_hex_color` (cases: `red`, `#fff`, `url(x)`, `#000000; background:url(x)`, `var(--x)`), `refuses_low_contrast` (ink on `surface_000` and `surface_100`, `on_accent` on `accent` under 4.5:1; `line` on `surface_000` under 3:1).
- `refuses_an_unknown_string_key`, `refuses_a_placeholder_mismatch`, `refuses_a_plural_where_a_sentence_is_expected` (and the reverse), `refuses_control_characters`, `refuses_a_link_in_a_string` (`://`), `refuses_an_overlong_string` (over 500 chars).
- `refuses_every_forbidden_default` (table-driven over the deny list below), `refuses_a_default_not_on_the_allowlist`, `refuses_an_unknown_first_run_step`.
- `hq-cli` `commands::pack::tests::validate_prints_every_problem_and_exits_nonzero` and `validate_accepts_the_light_example`.

## Security and privacy boundaries (each one a test)

A pack is untrusted input: it comes from outside the repo and may be passed around between installs.

| Threat | Rule | Test |
|---|---|---|
| Code in a pack | Directory holds only `pack.yaml`; no other entry of any kind | `refuses_an_extra_file`, `refuses_a_subdirectory`, `refuses_a_hidden_file` |
| Symlink escape | `symlink_metadata` on the dir and every entry; manifest opened with `O_NOFOLLOW`; length read through `take(MAX + 1)` | `refuses_a_symlinked_manifest`, `refuses_a_symlinked_pack_dir` |
| Size / YAML bombs | 256 KiB cap before parsing; YAML tags refused; serde_yaml's alias-expansion limit, tested | `refuses_a_manifest_over_256_kib`, `refuses_an_alias_bomb`, `refuses_a_yaml_tag` |
| Model-writable pack | `pack:` path must be absolute and outside `vault_path` (agents write the vault); `config_manage` refuses the `pack` key (add to `OWNER_ONLY_KEYS`, `crates/hq-tools-coding/src/coding/config.rs:12`); read once at start, no hot reload | `hq-core` `pack_inside_the_vault_is_refused`, `hq-tools-coding` `config_manage_refuses_the_pack_key` |
| CSS injection on web | Colors must match `^#[0-9A-Fa-f]{6}$`; web re-checks before `style.setProperty`, including a cached copy | `refuses_a_non_hex_color`, web `a cached pack with a bad color is dropped` |
| Phishing words | No control chars, no `://`, 500 char cap, placeholders must equal the base sentence's | string tests above |
| Widening security | `defaults` is an **allowlist** of dotted keys; a deny list is checked too as a second fence | `refuses_every_forbidden_default`, `hq-core` `pack_allowlist_names_real_keys`, `pack_allowlist_never_meets_the_deny_list` |
| Widening tools / skills | Pack lists only what to keep; the result is the intersection with stock | `hq-mcp` `pack_keeps_only_listed_categories`, `hq-agent` `pack_narrows_the_chat_tool_set_like_the_registry`, `hq-tools` `pack_keeps_only_listed_builtins_and_owner_off_still_wins` |
| Leaking which vertical runs here | `/api/pack` is behind the web token (no change to `web_path_is_guarded`, `crates/hq-web/src/auth.rs:123-128`) and carries only presentation | `hq-web` `pack_route_needs_the_token`, `serves_the_view_and_nothing_else` |
| Lite egress | Pack defaults merge before `effective_profile` and `enforce_lite`, so Lite checks see the final config | `hq-core` `lite_checks_run_on_the_pack_merged_config` |

**Allowlist of `defaults` keys (schema 1):** `default_model` (`crates/hq-core/src/config/mod.rs:200`), `chat_turn_timeout_secs` (`mod.rs:217`), `mobile.data_saver` (`crates/hq-core/src/config/profile.rs:80`), `governance.background_review` (`crates/hq-core/src/config/governance.rs:13`).

**Never settable by a pack (deny list, checked even if someone widens the allowlist):** any key containing `api_key`, `token`, `secret`, `password` or `key_file`; `profile`, `lite`, `vault_path`, `pack`; everything under `governance` except `background_review` (so `governance.bash.env_passthrough`, `.sandbox`, `.network`, `ask_owner`, `remote_mcp_ask`); every `web_*` key; `providers`, `backends`, `remote_mcp`, `github_write`, `skills` (packs use their own narrowing field), `self_update`, `backup`, `relay`, `mcp_connector`, `bridge`, `agent_host`, `companies`, `http_referer`, `searxng_url`, `web_search_peer`, `task_peer`, `url`, `local_only`.

## New types and signatures

### `crates/hq-pack/src/lib.rs` (new crate, re-exports the modules below)

```rust
pub const MANIFEST: &str = "pack.yaml";
pub const MAX_MANIFEST_BYTES: u64 = 256 * 1024;
pub const SCHEMA: u32 = 1;

// manifest.rs
#[derive(Debug, Clone, Deserialize)] #[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u32,
    pub name: String,
    pub version: String,
    #[serde(default)] pub brand: Brand,
    #[serde(default)] pub strings: BTreeMap<String, StringOverride>,
    #[serde(default)] pub tools: Option<ToolSelection>,
    #[serde(default)] pub skills: Option<SkillSelection>,
    #[serde(default)] pub defaults: BTreeMap<String, serde_yaml::Value>,
    #[serde(default)] pub first_run: Option<Vec<FirstRunStep>>,
}
#[derive(Debug, Clone, Default, Deserialize)] #[serde(deny_unknown_fields)]
pub struct Brand { pub app_name: Option<String>, #[serde(default)] pub mode: Mode, #[serde(default)] pub tokens: Tokens }
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)] #[serde(rename_all = "lowercase")]
pub enum Mode { #[default] Dark, Light }
#[derive(Debug, Clone, Default, Deserialize)] #[serde(deny_unknown_fields)]
pub struct Tokens { pub surface_000: Option<String>, /* ...one Option<String> per token in the table */ }
#[derive(Debug, Clone, Deserialize)] #[serde(untagged)]
pub enum StringOverride { Sentence(String), Plural(BTreeMap<String, String>) }
#[derive(Debug, Clone, Deserialize)] #[serde(deny_unknown_fields)]
pub struct ToolSelection { pub categories: Vec<String> }
#[derive(Debug, Clone, Deserialize)] #[serde(deny_unknown_fields)]
pub struct SkillSelection { pub builtin: Vec<String> }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)] #[serde(rename_all = "lowercase")]
pub enum FirstRunStep { Phone, Chat, Notifications }   // the ids in apps/hq-web/src/lib/getStarted.ts:23

// catalogue.rs: the base sentences, so overrides are checked against the real keys
const CATALOGUE: &str = include_str!("../../../apps/strings/en.yaml");   // precedent: crates/hq-net/src/init.rs:15
pub fn catalogue() -> &'static BTreeMap<String, BaseEntry>;               // OnceLock, parsed once
pub enum BaseEntry { Sentence { args: Vec<String> }, Plural { forms: Vec<String>, args: Vec<String> } }
// `args` = placeholders in order of first use, the order scripts/strings/build.ts:84-95 numbers them for Android

// policy.rs
pub const DEFAULT_KEYS: &[&str] = &["default_model", "chat_turn_timeout_secs", "mobile.data_saver", "governance.background_review"];
pub const DENIED_PREFIXES: &[&str] = &[/* the deny list above */];
pub const DENIED_FRAGMENTS: &[&str] = &["api_key", "token", "secret", "password", "key_file"];

// contrast.rs
pub fn contrast(fg: [u8; 3], bg: [u8; 3]) -> f64;   // WCAG 2.x relative luminance ratio
pub fn stock(mode: Mode) -> ResolvedTokens;          // today's dark and light values

// validate.rs
pub fn load_dir(dir: &Path) -> Result<Pack, Vec<Problem>>;   // fs checks, then validate_text
pub fn validate_text(text: &str) -> Result<Pack, Vec<Problem>>;
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum Problem {
    NotADirectory, Symlink(String), ExtraEntry(String), MissingManifest, TooLarge(u64),
    WorldWritable, NotUtf8, Yaml(String), YamlTag, Schema(u32), BadName, BadVersion,
    BadText { field: String, reason: &'static str },
    BadColor { token: &'static str, value: String },
    LowContrast { fg: &'static str, bg: &'static str, ratio: String },
    UnknownString(String), ShapeMismatch(String),
    PlaceholderMismatch { key: String, expected: Vec<String>, found: Vec<String> },
    ForbiddenDefault(String), UnknownDefault(String), BadDefaultValue(String),
}

#[derive(Debug, Clone)]
pub struct Pack {
    pub name: String,
    pub version: String,
    pub keep_categories: Option<Vec<String>>,
    pub keep_builtin_skills: Option<Vec<String>>,
    pub defaults: serde_json::Value,   // nested object built from the dotted keys
    pub view: PackView,
}
impl Pack {
    pub fn keeps_category(&self, category: &str) -> bool;
    pub fn keeps_builtin_skill(&self, name: &str) -> bool;
}
/// Everything the apps see. Nothing about tools, skills or defaults.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PackView {
    pub name: String, pub version: String, pub app_name: Option<String>, pub mode: Mode,
    pub tokens: BTreeMap<&'static str, String>,   // every token, resolved against stock(mode)
    pub strings: BTreeMap<String, ViewString>,
    pub first_run: Option<Vec<FirstRunStep>>,
}
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ViewString { #[serde(flatten)] pub text: ViewText, pub args: Vec<String> }
#[derive(Debug, Clone, Serialize, PartialEq)] #[serde(untagged)]
pub enum ViewText { Sentence { text: String }, Plural { forms: BTreeMap<String, String> } }
```

YAML tags: before deserializing, walk `serde_yaml::Value` and refuse any `Value::Tagged`. Default values: each must be a scalar whose type matches the stock default's type (checked in `hq-core`, which knows `HqConfig`; `hq-pack` checks scalar-ness only).

### `crates/hq-core/src/config/pack.rs` (new, keeps `mod.rs` from growing)

```rust
#[derive(Debug, Default, Deserialize)] struct PackProbe { #[serde(default)] pack: Option<PathBuf> }
/// Read `pack:` from file + env, load and check it, refuse a path inside the vault.
pub(super) fn load_pack(text: Option<&str>, vault_path: &Path) -> anyhow::Result<Option<Arc<hq_pack::Pack>>>;
/// The pack's defaults as a figment layer, type-checked against `HqConfig::default()`.
pub(super) fn defaults_layer(pack: &hq_pack::Pack) -> anyhow::Result<figment::providers::Serialized<serde_json::Value>>;
impl HqConfig {
    /// Both tool-set builders ask this one question (edition, then pack).
    pub fn drops_tool_category(&self, category: &str) -> bool {
        self.profile.drops_tool_category(category)
            || self.loaded_pack.as_ref().is_some_and(|p| !p.keeps_category(category))
    }
}
```

## Exact changes, by PR and lane

### PR 1 (Rust lane): manifest and validator crate. Builds: `hq-pack` only.
- `Cargo.toml:3-47` add `"crates/hq-pack"` to `members`; near `Cargo.toml:168` add `hq-pack = { path = "crates/hq-pack" }`. `Cargo.lock` is regenerated, never hand-merged (`scripts/resolve-generated.sh` on conflict).
- New `crates/hq-pack/{Cargo.toml, CLAUDE.md, src/{lib,manifest,catalogue,policy,contrast,validate}.rs, tests/{accept.rs, refuse.rs, fixtures/**}}`. Fixtures that need symlinks or modes are made in a `tempfile` dir at test time, not committed.
- `docs/PACKS.md` (manifest reference, token table, allowlist, deny list, how to turn on). `changelog.d/deployment-packs.added.md`.
- Gate: `cargo nextest run -p hq-pack`, `cargo clippy -p hq-pack --all-targets -- -D warnings`.

### PR 2 (Rust lane): load the pack, narrow tools and skills, `hq pack validate`, `/api/pack`. Builds: `hq-pack`, `hq-core`, `hq-tools`, `hq-tools-coding`, `hq-mcp`, `hq-agent`, `hq-web`, `hq-cli` (effectively the workspace).
- `crates/hq-core/Cargo.toml` add `hq-pack = { workspace = true }`.
- `crates/hq-core/src/config/mod.rs`
  - after `:133` add `#[serde(default, skip_serializing_if = "Option::is_none")] pub pack: Option<PathBuf>,` and `#[serde(skip)] pub loaded_pack: Option<Arc<hq_pack::Pack>>,` (skip keeps it out of `save_patch` output, `:848-866`, and out of figment defaults).
  - `file_layer_figment_from` (`:732-755`) gains a `pack: Option<&hq_pack::Pack>` argument: after `Figment::from(Serialized::defaults(base))` (`:750`) merge `pack::defaults_layer(p)?` before the file layer (`:751-753`). `file_layer_figment` (`:726-728`, used by `save_patch_to_path`) passes `None`.
  - `load_from_path` (`:785-799`): call `pack::load_pack(text, …)` first (probe like `InstanceTypeProbe`, `:596-605`, `:737-741`), pass it in, then set `config.loaded_pack`. Then `effective_profile` runs as today.
  - `mod pack;` next to `mod profile;` (`:22`).
- `crates/hq-core/src/config/profile.rs` unchanged; the new `HqConfig::drops_tool_category` lives in `config/pack.rs`.
- `crates/hq-mcp/src/registry.rs:161-167`: replace `config.map(|c| c.profile)` with the config itself; Lite branch keeps `LITE_CATEGORIES` and then also applies the pack; the other branch calls `c.drops_tool_category(t.category())`.
- `crates/hq-agent/src/builder/tools.rs:44-46`: `self.config.drops_tool_category(tool.category())` instead of `profile.drops_tool_category`.
- `crates/hq-tools/src/skill_model/shipped.rs:182-189` (`active_for`): also filter out built-ins the pack does not keep (`config.loaded_pack.as_ref().is_none_or(|p| p.keeps_builtin_skill(s.name))`). Owner `skills.builtin.off` still applies on top.
- `crates/hq-tools-coding/src/coding/config.rs:12`: `OWNER_ONLY_KEYS = &["github_write", "skills", "pack"]`.
- `crates/hq-web/src/pack_api.rs` (new): `pub(crate) async fn pack_handler(State<Arc<WsState>>) -> Response`: `204` when `hq_config.loaded_pack` is `None`, else `Json(&pack.view)`. Reads `WsState.hq_config` (`crates/hq-web/src/lib.rs:99`).
- `crates/hq-web/src/router.rs`: add `.route("/api/pack", get(pack_api::pack_handler))` beside the status routes (`:28-30`), so it sits under the token guard.
- `crates/hq-web/src/profile_gate.rs:18`: add `"/api/pack"` to `LITE_API` so Lite instances are branded too.
- `crates/hq-web/src/lib.rs`: `mod pack_api;`.
- `crates/hq-cli/src/commands/pack.rs` (new): `#[derive(Subcommand)] pub enum PackAction { Validate { dir: PathBuf, #[arg(long)] json: bool }, Show }`; `pub fn run(config: &HqConfig, action: PackAction) -> Result<()>`. `validate` prints every `Problem`, one per line, exits 1 on any; `show` prints the loaded pack's name, version, kept categories and skills.
- `crates/hq-cli/src/cli.rs`: beside `Skills(SkillsAction)` (`:695-696`) add `/// Check or show a deployment pack` `#[command(subcommand)] Pack(PackAction),`.
- `crates/hq-cli/src/dispatch.rs`: add `Commands::Pack(action) => commands::pack::run(config, action),` near `:413`; add `Commands::Pack(_)` to the `LiteRule::Open` arm (`:100-116`), since validating sends nothing anywhere.
- `crates/hq-cli/src/commands/mod.rs`: `pub mod pack;`.
- `crates/hq-core/CLAUDE.md`: one entry-point row for packs (the root `CLAUDE.md` is at 19.0 KB of its 20 KB cap; do not add there). `changelog.d/deployment-packs-load.added.md`.
- Gate: full workspace clippy, `cargo nextest run --workspace`, `cargo test --workspace --doc`.

### PR 3 (web lane): tokens, light mode, string overrides. Builds: `apps/hq-web` only (`bun install && bun run build`, `bun test`).
- `apps/hq-web/src/lib/pack.ts` (new): `export interface PackView {…}` mirroring the Rust view; `isPackView(v)` with the same hex check; `fetchPack(): Promise<PackView | null>` (signed-in fetch like the other `lib/*Api.ts`; 204 gives null); `applyPack(view: PackView | null)` sets each token's CSS variables on `document.documentElement`, sets `data-theme="light"` for light, and on null removes exactly what it set; cache under `hq-pack` in `localStorage` with every access in try/catch; `packMode(): 'light' | null`.
- `apps/hq-web/src/strings/index.ts:14-19` and `:24-29`: `t` and `tn` read `overrides[key]` first (`setStringOverrides(map)` exported, called by `applyPack`); `fill` unchanged.
- `apps/hq-web/src/lib/printTheme.ts:11`: `back` restores `packMode()` instead of always removing the attribute.
- `apps/hq-web/src/routes/__root.tsx:269-281`: apply the cached pack before first paint, then `fetchPack().then(applyPack)` after hello answers; re-run `document.title` (`:300`) when overrides change.
- `apps/hq-web/src/lib/pack.test.ts` (new): the web tests named above.

### PR 4 (Android lane): tokens and light mode. Builds: the Android app only.
- `apps/android/app/src/main/kotlin/example/hq/spike/ui/theme/PackPalette.kt` (new): `data class Palette(val light: Boolean, val surface000: Color, …)`; `object PackPalette { val StockDark: Palette; val StockLight: Palette; var current by mutableStateOf(StockDark); fun from(json: String): Palette? }` (rejects any non `#RRGGBB` value).
- `HqTheme.kt:16-36`: each mapped field becomes a getter, e.g. `val Surface000: Color get() = PackPalette.current.surface000`. The 2,046 call sites in 82 files do not change. Unmapped fields stay literals.
- `HqTheme.kt:66-77`: choose `lightColorScheme(...)` when `PackPalette.current.light`, and set `isAppearanceLightStatusBars` / `isAppearanceLightNavigationBars` from it in a `SideEffect`.
- `apps/android/app/src/main/kotlin/example/hq/spike/data/HqClient.kt` near `:91` (the `authed(...)` pattern): `suspend fun pack(): String?` (null on 204 or error).
- `apps/android/app/src/main/kotlin/example/hq/spike/ui/theme/PackStore.kt` (new): cache the last view in `SharedPreferences`, apply at start, refresh after connect; a 204 clears it.
- `ShellActivity.kt` (class at `:119`): apply the cached pack in `onCreate` before `setContent`, refresh after the client connects.
- Tests: `app/src/test/kotlin/example/hq/spike/ui/theme/PackPaletteTest.kt`.

### PR 5 (Android lane): string overrides and app name on the phone.
- `apps/android/app/src/main/kotlin/example/hq/spike/ui/theme/PackStrings.kt` (new): `class PackResources(base: Resources, overrides: Map<String, ViewString>) : Resources(base.assets, base.displayMetrics, base.configuration)` overriding `getString(id)`, `getString(id, vararg)`, `getText(id)`, `getQuantityString(...)`; looks up `getResourceEntryName(id)` (catalogue keys are the resource names, `scripts/strings/build.ts:98-104`), turns `{name}` into `%N$s` using the view's `args` order. `fun wrap(base: Context): Context`.
- `attachBaseContext` override in `ShellActivity`, `CaptureActivity` (`capture/CaptureActivity.kt:69`), `VoiceActivity` (`voice/VoiceActivity.kt:72`), `PairingActivity` (`ui/pairing/PairingActivity.kt:19`). Compose `stringResource` and `pluralStringResource` read the activity's resources, so the 957 + 31 Compose call sites follow; the 231 `getString` sites on an activity context follow too.
- Tests: `PackStringsTest.kt`.

### PR 6 (web lane): first-run steps.
- `apps/hq-web/src/lib/getStarted.ts`: the item list is filtered and ordered by `PackView.first_run` when set; test in `getStarted.test.ts` (`pack order and subset are kept`).

## File ownership by lane

- **Rust lane** (PRs 1, 2): `Cargo.toml`, `Cargo.lock` (generated), `crates/hq-pack/**`, `crates/hq-core/{Cargo.toml, CLAUDE.md, src/config/mod.rs, src/config/pack.rs}`, `crates/hq-mcp/src/registry.rs`, `crates/hq-agent/src/builder/tools.rs`, `crates/hq-tools/src/skill_model/shipped.rs`, `crates/hq-tools-coding/src/coding/config.rs`, `crates/hq-web/src/{lib.rs, router.rs, profile_gate.rs, pack_api.rs}`, `crates/hq-cli/src/{cli.rs, dispatch.rs, commands/mod.rs, commands/pack.rs}`, `docs/PACKS.md`, `changelog.d/*`.
- **Web lane** (PRs 3, 6): `apps/hq-web/src/{lib/pack.ts, lib/pack.test.ts, strings/index.ts, lib/printTheme.ts, routes/__root.tsx, lib/getStarted.ts, lib/getStarted.test.ts}`.
- **Android lane** (PRs 4, 5): `apps/android/app/src/main/kotlin/example/hq/spike/ui/theme/{HqTheme.kt, PackPalette.kt, PackStore.kt, PackStrings.kt}`, `data/HqClient.kt`, the four activities, `app/src/test/.../ui/theme/*Test.kt`.
- Nobody edits `apps/strings/en.yaml`, `en.gen.ts` or `strings_catalogue.xml` in this workstream.
- Web and Android depend only on the `/api/pack` JSON shape from PR 2; they can start against `PackView`'s serialization test as the contract.

## Build footprint

| PR | Must compile and test |
|---|---|
| 1 | `hq-pack` (new leaf, about four small deps already in the workspace) |
| 2 | `hq-pack`, `hq-core` and every dependent: in practice the whole workspace, since `hq-core` is at the root |
| 3, 6 | `apps/hq-web` (bun), no Rust |
| 4, 5 | Android app (gradle), no Rust |

`include_str!` of `apps/strings/en.yaml` adds about 255 KB to the `hq` binary and makes `hq-pack` rebuild when the catalogue changes.

## Risks

- **Catalogue drift:** a string key a pack overrides can be renamed later; the pack then fails validation at start. Mitigation: the error names the key; `hq pack validate` is the upgrade check. Covered by `refuses_an_unknown_string_key`.
- **Hard-coded "HQ" in sentences:** many sentences say "HQ". The app name changes only where the pack overrides those sentences; there is no find-and-replace across sentences (the catalogue forbids fragments). `docs/PACKS.md` lists the sentences that name the app.
- **Android getter cost:** 2,046 reads become state reads. They are cheap and only recompose when the palette changes (once per start).
- **Android first frame:** the window background in `res/values/themes.xml` stays black, so a light pack flashes black for one frame until the cached palette applies. Accepted for now.
- **`Resources` subclass:** the constructor is deprecated but stable; widgets and notifications built from the application context keep stock words until a later PR wraps the application.
- **Pack failing at start stops HQ** on a phone that cannot easily edit its config. Mitigation: `hq pack validate` before install; the phone app can unset `HQ_PACK`.
- **Merge order:** pack defaults must stay below the file and env. Covered by `owner_file_beats_pack_defaults` and `env_beats_pack_defaults` in `hq-core`.

## Open questions (default taken)

1. Pack invalid at start: refuse to start, or start stock with a warning? **Default: refuse to start.**
2. `/api/pack` open like `/api/hello` (branded sign-in screen) or behind the token? **Default: behind the token; clients cache the last view, so the sign-in screen is branded after the first sign-in.**
3. Launcher label, PWA `manifest.json` name and icons: build-time or server-rendered? **Default: not now** (see below).
4. `.DS_Store` and similar files in the pack directory: ignore or refuse? **Default: refuse (strict, no exceptions).**
5. Tool categories in `tools.categories` that no tool has: refuse or warn? **Default: `hq pack validate` warns in PR 2 (it can see the registry); `hq-pack` checks syntax only.**
6. Where a pack lives on disk: **default: anywhere the owner picks outside the vault; packs are kept beside this repo, never in it.**

## Explicitly not built

- More than one pack at a time, pack layering, a pack store or download, signed packs.
- Images, fonts, icons, skill bodies, prompts or any file other than `pack.yaml`.
- Adding or switching on tools, skills, MCP servers or providers; setting any key outside the allowlist.
- Launcher label, PWA manifest name, app id or icon changes; per-vertical APK or web builds.
- Translations or locales other than `en`; editing the strings catalogue or its generated outputs.
- Hot reload of a changed pack (a restart picks it up).
- The desktop window beyond what the web app already gives it.
