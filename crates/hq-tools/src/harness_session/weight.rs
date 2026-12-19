//! How heavy a piece of work is, and how heavy a lane can take.
//!
//! The chooser (`choose.rs`) used to see every start as the same size, so the first lane of the
//! owner's list took a typo fix and a week-long refactor alike, and the lanes below it were only
//! reached when the first was full. Two small facts fix that without any model judging anything:
//!
//! * the work gets a [`Weight`] from signals HQ can count: the purpose, the size of the brief, how
//!   many paths it owns, the size of the diff under review, or a hint the caller named;
//! * each lane has a ceiling, the heaviest work it is trusted with by default
//!   ([`default_ceiling`]), which the owner can change per profile (`harness_profiles.<n>.weight`).
//!
//! Standard work is ranked exactly as before. Light work prefers the lanes with the lowest ceiling,
//! so the strong subscriptions are kept for work that needs them, and heavy work puts the lanes
//! below its weight last. Nothing here refuses a lane: the fit only orders, after the hard gates
//! and the allowance group (`choose::pick_with`).

use hq_core::config::AgentHostConfig;

use super::Purpose;
use super::review_profile::{ReviewProfile, Size};

/// How demanding a piece of work is, or how demanding a lane is trusted to take.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Weight {
    Light,
    #[default]
    Standard,
    Heavy,
}

impl Weight {
    pub fn as_str(self) -> &'static str {
        match self {
            Weight::Light => "light",
            Weight::Standard => "standard",
            Weight::Heavy => "heavy",
        }
    }

    /// `light`, `standard` or `heavy`, or a plain synonym a small model is likely to write.
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "light" | "small" | "simple" | "easy" | "quick" => Some(Weight::Light),
            "standard" | "normal" | "medium" | "default" => Some(Weight::Standard),
            "heavy" | "large" | "hard" | "complex" | "big" => Some(Weight::Heavy),
            _ => None,
        }
    }
}

/// A brief longer than this many characters (prompt, goal and done criteria together) is heavy
/// code work.
pub const HEAVY_BRIEF_CHARS: usize = 3000;
/// A coding session that owns this many paths or more is heavy.
pub const HEAVY_OWNS: usize = 6;
/// A research brief longer than this is more than a light errand.
pub const LONG_RESEARCH_CHARS: usize = 2500;

/// What HQ can count about a start before it chooses the lane.
#[derive(Debug, Clone, Default)]
pub struct Signals<'a> {
    pub purpose: Option<Purpose>,
    /// The `weight` argument, when the caller named one.
    pub hint: Option<Weight>,
    /// Characters of the prompt, goal and done criteria together.
    pub brief_chars: usize,
    /// Paths the session says it owns.
    pub owns: usize,
    /// The diff under review, when the start is a review of a builder's work.
    pub review: Option<&'a ReviewProfile>,
}

impl<'a> Signals<'a> {
    /// What a `harness_session_spawn` call says about its work: the `weight` hint, how much text
    /// the brief holds and how many paths the session owns.
    pub fn from_args(
        args: &serde_json::Value,
        purpose: Option<Purpose>,
        review: Option<&'a ReviewProfile>,
    ) -> Self {
        let text = |k: &str| {
            args.get(k)
                .and_then(|v| v.as_str())
                .map_or(0, |s| s.chars().count())
        };
        Self {
            purpose,
            hint: args
                .get("weight")
                .and_then(|v| v.as_str())
                .and_then(Weight::parse),
            brief_chars: text("prompt") + text("goal") + text("done_criteria"),
            owns: args
                .get("owns")
                .and_then(|v| v.as_array())
                .map_or(0, Vec::len),
            review,
        }
    }
}

/// The weight chosen for a start, and the words that say why.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Work {
    pub weight: Weight,
    pub why: String,
    /// The allowance policy of the chat's charter, when one is in force: how the lanes are paced
    /// for this start (`charter_pacing`). `None` routes as before.
    pub pacing: Option<super::charter_pacing::Paced>,
}

impl Work {
    /// Standard work with no reason to give: what every start was before this module.
    pub fn standard() -> Self {
        Self::default()
    }

    fn of(weight: Weight, why: &str) -> Self {
        Self {
            weight,
            why: why.to_string(),
            pacing: None,
        }
    }
}

/// The weight of the work, from plain counts and rules. A caller's hint wins, either way.
///
/// Code is never treated as light on its own: a short brief says little about how hard the change
/// is, so only an explicit hint sends a coding start to the lighter lanes.
pub fn assess(s: &Signals) -> Work {
    if let Some(w) = s.hint {
        return Work::of(w, "named by the caller");
    }
    match s.purpose.unwrap_or(Purpose::Code) {
        Purpose::Review => match s.review {
            Some(p) if p.touches_security => {
                Work::of(Weight::Heavy, "the diff touches security code")
            }
            Some(p) if p.size == Size::Large => Work::of(Weight::Heavy, "a large diff"),
            Some(p) if p.size == Size::Small => Work::of(Weight::Light, "a small diff"),
            _ => Work::standard(),
        },
        Purpose::Monitor => Work::of(Weight::Light, "watching other sessions"),
        Purpose::General => Work::of(Weight::Light, "an odd job"),
        Purpose::Research if s.brief_chars > LONG_RESEARCH_CHARS => {
            Work::of(Weight::Standard, "a long research brief")
        }
        Purpose::Research => Work::of(Weight::Light, "a short research brief"),
        Purpose::Code if s.brief_chars > HEAVY_BRIEF_CHARS => {
            Work::of(Weight::Heavy, "a long brief")
        }
        Purpose::Code if s.owns >= HEAVY_OWNS => Work::of(Weight::Heavy, "it owns many paths"),
        Purpose::Code => Work::standard(),
    }
}

/// The heaviest work a built-in agent is trusted with unless the owner says otherwise. A guess, and
/// only an ordering: the owner's `harness_profiles.<n>.weight` replaces it, and a lane's real record
/// (`helper_scorecard`) still demotes it.
pub fn default_ceiling(canonical: &str) -> Weight {
    match canonical {
        "claude-code" | "codex" => Weight::Heavy,
        "pi" | "qwen" | "kimi" => Weight::Light,
        _ => Weight::Standard,
    }
}

/// The ceiling of one profile: its own `weight`, else the built-in default of the agent it is
/// built on.
pub fn profile_ceiling(cfg: &AgentHostConfig, name: &str) -> Weight {
    let canon = super::spec::canonical_name(name);
    let profile = cfg
        .harness_profiles
        .get(name)
        .or_else(|| cfg.harness_profiles.get(canon));
    if let Some(w) = profile
        .and_then(|p| p.weight.as_deref())
        .and_then(Weight::parse)
    {
        return w;
    }
    match profile {
        Some(p) if !p.base.is_empty() => default_ceiling(super::spec::canonical_name(&p.base)),
        _ => default_ceiling(canon),
    }
}

/// How far a lane with `ceiling` is from what `work` needs, smallest first (0 is the best fit).
/// Standard work sees no difference between lanes, so its order is the owner's.
pub fn misfit(work: Weight, ceiling: Weight) -> u8 {
    let rank = |w: Weight| match w {
        Weight::Light => 0u8,
        Weight::Standard => 1,
        Weight::Heavy => 2,
    };
    match work {
        Weight::Standard => 0,
        // The weaker the lane that can still do it, the better: strong lanes are kept back.
        Weight::Light => rank(ceiling),
        // A lane under the work's weight goes last.
        Weight::Heavy => 2 - rank(ceiling),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(languages: &[&str], lines: usize, size: Size, security: bool) -> ReviewProfile {
        ReviewProfile {
            languages: languages.iter().map(|s| s.to_string()).collect(),
            diff_lines: lines,
            size,
            touches_security: security,
        }
    }

    #[test]
    fn a_hint_wins_either_way() {
        for (hint, want) in [
            (Weight::Light, Weight::Light),
            (Weight::Heavy, Weight::Heavy),
        ] {
            let w = assess(&Signals {
                purpose: Some(Purpose::Code),
                hint: Some(hint),
                brief_chars: 10_000,
                ..Default::default()
            });
            assert_eq!(w.weight, want);
            assert!(w.why.contains("caller"));
        }
    }

    #[test]
    fn hints_accept_plain_synonyms_and_nothing_else() {
        assert_eq!(Weight::parse(" Simple "), Some(Weight::Light));
        assert_eq!(Weight::parse("medium"), Some(Weight::Standard));
        assert_eq!(Weight::parse("COMPLEX"), Some(Weight::Heavy));
        assert_eq!(Weight::parse("gigantic"), None);
    }

    #[test]
    fn code_is_standard_unless_the_brief_or_the_paths_are_large() {
        let code = |chars, owns| {
            assess(&Signals {
                purpose: Some(Purpose::Code),
                brief_chars: chars,
                owns,
                ..Default::default()
            })
            .weight
        };
        // A short brief is not a light job: only a hint makes code light.
        assert_eq!(code(40, 1), Weight::Standard);
        assert_eq!(code(HEAVY_BRIEF_CHARS, 0), Weight::Standard);
        assert_eq!(code(HEAVY_BRIEF_CHARS + 1, 0), Weight::Heavy);
        assert_eq!(code(100, HEAVY_OWNS - 1), Weight::Standard);
        assert_eq!(code(100, HEAVY_OWNS), Weight::Heavy);
    }

    #[test]
    fn a_spawn_call_is_read_for_its_hint_its_brief_and_its_paths() {
        let args = serde_json::json!({
            "prompt": "x".repeat(2000),
            "goal": "y".repeat(1500),
            "owns": ["a", "b", "c", "d", "e", "f"],
            "weight": "Simple",
        });
        let s = Signals::from_args(&args, Some(Purpose::Code), None);
        assert_eq!(s.hint, Some(Weight::Light));
        assert_eq!(s.brief_chars, 3500);
        assert_eq!(s.owns, 6);
        // Without the hint the same call is heavy code, and a bad hint is ignored.
        let args = serde_json::json!({ "prompt": "x".repeat(3500), "weight": "gigantic" });
        let s = Signals::from_args(&args, Some(Purpose::Code), None);
        assert_eq!(s.hint, None);
        assert_eq!(assess(&s).weight, Weight::Heavy);
    }

    #[test]
    fn no_purpose_is_read_as_code() {
        assert_eq!(assess(&Signals::default()).weight, Weight::Standard);
    }

    #[test]
    fn watching_odd_jobs_and_short_research_are_light() {
        let w = |p, chars| {
            assess(&Signals {
                purpose: Some(p),
                brief_chars: chars,
                ..Default::default()
            })
            .weight
        };
        assert_eq!(w(Purpose::Monitor, 5000), Weight::Light);
        assert_eq!(w(Purpose::General, 5000), Weight::Light);
        assert_eq!(w(Purpose::Research, 300), Weight::Light);
        assert_eq!(
            w(Purpose::Research, LONG_RESEARCH_CHARS + 1),
            Weight::Standard
        );
    }

    #[test]
    fn a_review_weighs_what_it_reviews() {
        let w = |p: Option<ReviewProfile>| {
            assess(&Signals {
                purpose: Some(Purpose::Review),
                review: p.as_ref(),
                ..Default::default()
            })
            .weight
        };
        assert_eq!(w(None), Weight::Standard);
        assert_eq!(
            w(Some(profile(&["rust"], 40, Size::Small, false))),
            Weight::Light
        );
        assert_eq!(
            w(Some(profile(&["rust"], 250, Size::Medium, false))),
            Weight::Standard
        );
        assert_eq!(
            w(Some(profile(&["rust"], 900, Size::Large, false))),
            Weight::Heavy
        );
        // Security wins over a small diff.
        assert_eq!(
            w(Some(profile(&["rust"], 20, Size::Small, true))),
            Weight::Heavy
        );
    }

    #[test]
    fn built_in_ceilings_keep_the_strong_lanes_for_heavy_work() {
        assert_eq!(default_ceiling("claude-code"), Weight::Heavy);
        assert_eq!(default_ceiling("codex"), Weight::Heavy);
        assert_eq!(default_ceiling("opencode"), Weight::Standard);
        assert_eq!(default_ceiling("github-copilot"), Weight::Standard);
        assert_eq!(default_ceiling("pi"), Weight::Light);
        assert_eq!(default_ceiling("something-new"), Weight::Standard);
    }

    #[test]
    fn a_profile_takes_its_own_weight_else_its_bases() {
        let mut cfg = AgentHostConfig::default();
        cfg.harness_profiles.insert(
            "opencode-lean".into(),
            hq_core::config::HarnessProfileConfig {
                base: "opencode".into(),
                weight: Some("light".into()),
                ..Default::default()
            },
        );
        cfg.harness_profiles.insert(
            "codex-b".into(),
            hq_core::config::HarnessProfileConfig {
                base: "codex".into(),
                ..Default::default()
            },
        );
        cfg.harness_profiles.insert(
            "typo".into(),
            hq_core::config::HarnessProfileConfig {
                base: "pi".into(),
                weight: Some("gigantic".into()),
                ..Default::default()
            },
        );
        assert_eq!(profile_ceiling(&cfg, "opencode-lean"), Weight::Light);
        assert_eq!(profile_ceiling(&cfg, "codex-b"), Weight::Heavy);
        // A word that is not a weight is ignored, so the base decides.
        assert_eq!(profile_ceiling(&cfg, "typo"), Weight::Light);
        assert_eq!(profile_ceiling(&cfg, "opencode"), Weight::Standard);
    }

    #[test]
    fn misfit_orders_lanes_by_the_work() {
        use Weight::*;
        // Standard work sees every lane alike.
        assert!(
            [Light, Standard, Heavy]
                .iter()
                .all(|c| misfit(Standard, *c) == 0)
        );
        // Light work prefers the weakest lane that can do it.
        assert!(misfit(Light, Light) < misfit(Light, Standard));
        assert!(misfit(Light, Standard) < misfit(Light, Heavy));
        // Heavy work prefers the strongest, and a light lane is last.
        assert!(misfit(Heavy, Heavy) < misfit(Heavy, Standard));
        assert!(misfit(Heavy, Standard) < misfit(Heavy, Light));
    }
}
