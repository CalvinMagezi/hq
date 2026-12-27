//! `ask_owner`: the shape of a question HQ puts to the owner, and of the owner's answer.
//!
//! Pure and free of storage, so the tool (`hq-agent`), the table (`hq-db`) and the Inbox routes
//! (`hq-web`) all read the same limits. A question has 1 to 3 parts, each with 2 to 4 options.
//! The apps always add "Other" with free text; the model cannot remove it and does not list it.
//! The risk of an ask is worked out here from its words, never taken from the model, except that
//! the model may say an ask is more harmless than "R1" only when nothing in it is sensitive.
//!
//! Brief: `Notebooks/Projects/Agent-HQ/Proactive-Daemon-Heartbeat-Approvals-Ask-Design-2026-12-19.md`,
//! section 5.1.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const MAX_QUESTIONS: usize = 3;
pub const MIN_OPTIONS: usize = 2;
pub const MAX_OPTIONS: usize = 4;
pub const MAX_TITLE_CHARS: usize = 60;
pub const MAX_CONTEXT_CHARS: usize = 300;
pub const MAX_HEADER_CHARS: usize = 12;
pub const MAX_QUESTION_CHARS: usize = 300;
pub const MAX_LABEL_CHARS: usize = 60;
pub const MAX_NOTE_CHARS: usize = 140;
pub const MAX_OTHER_CHARS: usize = 500;
pub const MAX_ID_CHARS: usize = 16;
/// The only value `default_after.after` takes today: the third unanswered try of the outreach
/// ladder (brief 3.5). Nothing in this crate runs the ladder; the value is stored for the pulse.
pub const AFTER_THIRD_TRY: &str = "try3";

/// How soon the owner is wanted. It drives the outreach ladder and the sleep rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Urgency {
    Now,
    #[default]
    Today,
    Whenever,
}

impl Urgency {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "now" => Some(Self::Now),
            "today" => Some(Self::Today),
            "whenever" => Some(Self::Whenever),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Now => "now",
            Self::Today => "today",
            Self::Whenever => "whenever",
        }
    }
}

/// How much a wrong choice would cost, in the tiers `notice_words` uses. R0 is fully reversible.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Risk {
    R0,
    R1,
    R2,
    R3,
}

impl Risk {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::R0 => "R0",
            Self::R1 => "R1",
            Self::R2 => "R2",
            Self::R3 => "R3",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "R0" => Some(Self::R0),
            "R1" => Some(Self::R1),
            "R2" => Some(Self::R2),
            "R3" => Some(Self::R3),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskOption {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub recommended: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consequence: Option<String>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskQuestion {
    pub id: String,
    pub header: String,
    pub question: String,
    #[serde(default)]
    pub multi: bool,
    pub options: Vec<AskOption>,
    /// Set only by HQ, from a sign-in page it read. [`AskSpec::parse`] never takes it from the
    /// model's arguments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_in: Option<SignIn>,
}

/// A sign-in that waits for the owner's phone, as the apps show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignIn {
    /// The identity provider, from HQ's own list.
    pub site: String,
    /// The number to enter or tap on the phone. Only the question's card carries it: never a
    /// title, a context line or anything a push, a watch or a lock screen shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<String>,
}

/// The option that asks the page for a new request.
pub const SIGN_IN_AGAIN: &str = "again";
/// The option that leaves the sign-in unfinished.
pub const SIGN_IN_STOP: &str = "stop";
const MAX_WHY_CHARS: usize = 200;

/// What HQ does by itself when the owner never answers (brief decision 3). Only for an ask whose
/// every option is R0, so the default can always be undone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DefaultAfter {
    pub option: String,
    pub after: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AskSpec {
    pub title: String,
    pub context: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initiative_id: Option<String>,
    pub urgency: Urgency,
    pub risk: Risk,
    pub questions: Vec<AskQuestion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_after: Option<DefaultAfter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
}

/// One question's answer: the option ids picked, and the owner's own words when they used "Other".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Answer {
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub other: Option<String>,
}

/// Answers by question id. Ordered, so the same answers always store the same bytes.
pub type Answers = BTreeMap<String, Answer>;

fn text_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn too_long(what: &str, limit: usize, text: &str) -> Result<(), String> {
    if text.chars().count() > limit {
        return Err(format!("keep `{what}` under {limit} characters"));
    }
    Ok(())
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.chars().count() <= MAX_ID_CHARS
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn optional_text(v: &Value, key: &str, limit: usize) -> Result<Option<String>, String> {
    match text_of(v, key) {
        Some(t) => {
            let t = one_line(t);
            too_long(key, limit, &t)?;
            Ok(Some(t))
        }
        None => Ok(None),
    }
}

impl AskSpec {
    /// Reads the tool's arguments, with every limit of the brief. Ids the model leaves out are
    /// made up (`q1`, `a`, `b`); ids it gives must be short and plain.
    pub fn parse(args: &Value) -> Result<Self, String> {
        let title = one_line(text_of(args, "title").ok_or("give `title`")?);
        too_long("title", MAX_TITLE_CHARS, &title)?;
        let context = optional_text(args, "context", MAX_CONTEXT_CHARS)?.unwrap_or_default();
        let raw_questions = args
            .get("questions")
            .and_then(Value::as_array)
            .ok_or("give `questions`: a list of 1 to 3 questions")?;
        if raw_questions.is_empty() || raw_questions.len() > MAX_QUESTIONS {
            return Err(format!("give 1 to {MAX_QUESTIONS} questions"));
        }
        let mut questions = Vec::new();
        let mut seen_questions = HashSet::new();
        for (qi, raw) in raw_questions.iter().enumerate() {
            let id = text_of(raw, "id")
                .map(str::to_string)
                .unwrap_or_else(|| format!("q{}", qi + 1));
            if !valid_id(&id) || !seen_questions.insert(id.clone()) {
                return Err(format!(
                    "question id `{id}` must be unique, plain letters, digits, - or _, and at most {MAX_ID_CHARS} characters"
                ));
            }
            let question =
                one_line(text_of(raw, "question").ok_or("each question needs `question`")?);
            too_long("question", MAX_QUESTION_CHARS, &question)?;
            let header = match text_of(raw, "header") {
                Some(h) => one_line(h),
                // No header is better than the question's first letters cut off mid-word.
                None => String::new(),
            };
            too_long("header", MAX_HEADER_CHARS, &header)?;
            let multi = raw.get("multi").and_then(Value::as_bool).unwrap_or(false);
            let raw_options = raw
                .get("options")
                .and_then(Value::as_array)
                .ok_or("each question needs `options`")?;
            if !(MIN_OPTIONS..=MAX_OPTIONS).contains(&raw_options.len()) {
                return Err(format!(
                    "each question takes {MIN_OPTIONS} to {MAX_OPTIONS} options; the owner can always type their own answer under Other, so do not add one"
                ));
            }
            let mut options = Vec::new();
            let mut seen_options = HashSet::new();
            for (oi, o) in raw_options.iter().enumerate() {
                let oid = text_of(o, "id")
                    .map(str::to_string)
                    .unwrap_or_else(|| ((b'a' + oi as u8) as char).to_string());
                if !valid_id(&oid) || !seen_options.insert(oid.clone()) {
                    return Err(format!(
                        "option id `{oid}` must be unique, plain letters, digits, - or _, and at most {MAX_ID_CHARS} characters"
                    ));
                }
                let label = one_line(text_of(o, "label").ok_or("each option needs `label`")?);
                too_long("label", MAX_LABEL_CHARS, &label)?;
                options.push(AskOption {
                    id: oid,
                    label,
                    recommended: o
                        .get("recommended")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    description: optional_text(o, "description", MAX_NOTE_CHARS)?,
                    consequence: optional_text(o, "consequence", MAX_NOTE_CHARS)?,
                });
            }
            if options.iter().filter(|o| o.recommended).count() > 1 {
                return Err("mark at most one option per question as recommended".into());
            }
            questions.push(AskQuestion {
                id,
                header,
                question,
                multi,
                options,
                sign_in: None,
            });
        }
        let urgency = match text_of(args, "urgency") {
            Some(u) => Urgency::parse(u).ok_or("`urgency` is now, today or whenever")?,
            None => Urgency::default(),
        };
        let confidence = match args.get("confidence").and_then(Value::as_f64) {
            Some(c) if (0.0..=1.0).contains(&c) => Some(c),
            Some(_) => return Err("`confidence` is a number from 0 to 1".into()),
            None => None,
        };
        let hint = match text_of(args, "risk") {
            Some(r) => match Risk::parse(r) {
                Some(r @ (Risk::R0 | Risk::R1)) => Some(r),
                _ => return Err("`risk` may be R0 or R1; HQ works out anything higher".into()),
            },
            None => None,
        };
        let mut spec = Self {
            title,
            context,
            task_id: optional_text(args, "task_id", 80)?,
            initiative_id: optional_text(args, "initiative_id", 80)?,
            urgency,
            risk: Risk::R1,
            questions,
            default_after: None,
            confidence,
        };
        spec.risk = spec.worked_out_risk(hint);
        spec.default_after = spec.parse_default_after(args.get("default_after"))?;
        Ok(spec)
    }

    /// Anything sensitive in the ask makes it R2, whatever the model says. Otherwise the model's
    /// own hint (R0 or R1) stands, and without one an ask is R1.
    fn worked_out_risk(&self, hint: Option<Risk>) -> Risk {
        if self.texts().any(crate::quick_replies::is_sensitive) {
            return Risk::R2;
        }
        hint.unwrap_or(Risk::R1)
    }

    fn texts(&self) -> impl Iterator<Item = &str> {
        let own = [self.title.as_str(), self.context.as_str()];
        let parts = self.questions.iter().flat_map(|q| {
            std::iter::once(q.question.as_str()).chain(q.options.iter().flat_map(|o| {
                [
                    Some(o.label.as_str()),
                    o.description.as_deref(),
                    o.consequence.as_deref(),
                ]
                .into_iter()
                .flatten()
            }))
        });
        own.into_iter().chain(parts)
    }

    fn parse_default_after(&self, raw: Option<&Value>) -> Result<Option<DefaultAfter>, String> {
        let Some(raw) = raw.filter(|v| !v.is_null()) else {
            return Ok(None);
        };
        if self.risk != Risk::R0 {
            return Err(
                "`default_after` is only for an ask that is fully reversible: say `risk` R0 and keep sensitive words out of it"
                    .into(),
            );
        }
        if self.questions.len() != 1 || self.questions[0].multi {
            return Err("`default_after` needs one single-choice question".into());
        }
        let option = text_of(raw, "option").ok_or("`default_after` needs `option`")?;
        if !self.questions[0].options.iter().any(|o| o.id == option) {
            return Err("`default_after.option` is not one of the options".into());
        }
        let after = text_of(raw, "after").unwrap_or(AFTER_THIRD_TRY);
        if after != AFTER_THIRD_TRY {
            return Err(format!("`default_after.after` is `{AFTER_THIRD_TRY}`"));
        }
        Ok(Some(DefaultAfter {
            option: option.to_string(),
            after: after.to_string(),
        }))
    }

    /// The card of a sign-in that waits for the owner's phone. `why` is what HQ is signing in
    /// for.
    pub fn sign_in_waiting(site: &str, number: Option<&str>, why: &str) -> Self {
        let question = match number {
            Some(_) => "Enter the number in your authenticator app. HQ carries on by itself.",
            None => "Approve the sign-in on your phone. HQ carries on by itself.",
        };
        Self::sign_in_card(
            format!("{site} sign-in is waiting for you"),
            question,
            ("Send a new one", "Stop"),
            why,
            SignIn {
                site: site.to_string(),
                number: number.map(str::to_string),
            },
        )
    }

    /// The card left behind when a sign-in was not finished: it carries no number.
    pub fn sign_in_unfinished(site: &str, why: &str) -> Self {
        Self::sign_in_card(
            format!("{site} sign-in was not finished"),
            "Try the sign-in again?",
            ("Try again", "Leave it"),
            why,
            SignIn {
                site: site.to_string(),
                number: None,
            },
        )
    }

    fn sign_in_card(
        title: String,
        question: &str,
        (again, stop): (&str, &str),
        why: &str,
        sign_in: SignIn,
    ) -> Self {
        let option = |id: &str, label: &str| AskOption {
            id: id.into(),
            label: label.into(),
            recommended: false,
            description: None,
            consequence: None,
        };
        let why: String = one_line(why).chars().take(MAX_WHY_CHARS).collect();
        // The model's few words come without a full stop, and the two read as one sentence.
        let full_stop = if why.is_empty() || why.ends_with(['.', '!', '?', '…']) {
            ""
        } else {
            "."
        };
        let context = format!("{why}{full_stop} Only approve a sign-in you expected.");
        Self {
            title: title.chars().take(MAX_TITLE_CHARS).collect(),
            context: context.trim().to_string(),
            task_id: None,
            initiative_id: None,
            urgency: Urgency::Now,
            // Either option only asks a page again or gives up.
            risk: Risk::R1,
            questions: vec![AskQuestion {
                id: "sign_in".into(),
                header: "Sign-in".into(),
                question: question.into(),
                multi: false,
                options: vec![option(SIGN_IN_AGAIN, again), option(SIGN_IN_STOP, stop)],
                sign_in: Some(sign_in),
            }],
            default_after: None,
            confidence: None,
        }
    }

    /// See [`quick`].
    pub fn quick(&self) -> Option<Value> {
        quick(&self.questions, self.risk)
    }

    /// The yes/no form `owner_ask` maps onto: one question with the options `yes` and `no`.
    pub fn yes_no(question: &str, why: Option<&str>) -> Result<Self, String> {
        Self::parse(&json!({
            "title": question.chars().take(MAX_TITLE_CHARS).collect::<String>(),
            "context": why.unwrap_or_default().chars().take(MAX_CONTEXT_CHARS).collect::<String>(),
            "questions": [{
                "id": "answer",
                "header": "Yes or no",
                "question": question,
                "options": [{"id": "yes", "label": "Yes"}, {"id": "no", "label": "No"}],
            }],
        }))
    }
}

/// The one question a lock-screen button can answer: a single single-choice question on an ask
/// that is not high risk. Top two options, the recommended one first.
pub fn quick(questions: &[AskQuestion], risk: Risk) -> Option<Value> {
    let [q] = questions else {
        return None;
    };
    if q.multi || risk > Risk::R1 {
        return None;
    }
    let mut options: Vec<&AskOption> = q.options.iter().collect();
    options.sort_by_key(|o| !o.recommended);
    let top: Vec<Value> = options
        .iter()
        .take(2)
        .map(|o| json!({ "id": o.id, "label": o.label }))
        .collect();
    Some(json!({ "question_id": q.id, "options": top }))
}

/// Reads the owner's answer against the questions it was for. Every question must be answered:
/// a single-choice one with exactly one option or "Other" text, a multiple-choice one with at least
/// one of either. "Other" text is kept as typed (trimmed), at most [`MAX_OTHER_CHARS`].
pub fn validate_answers(questions: &[AskQuestion], raw: &Value) -> Result<Answers, String> {
    let given = raw
        .as_object()
        .ok_or("send `answers` as an object with one entry per question")?;
    if let Some(unknown) = given
        .keys()
        .find(|k| !questions.iter().any(|q| &q.id == *k))
    {
        return Err(format!("there is no question `{unknown}`"));
    }
    let mut out = Answers::new();
    for q in questions {
        let entry = given
            .get(&q.id)
            .ok_or_else(|| format!("answer the question `{}` too", q.id))?;
        let mut options: Vec<String> = Vec::new();
        for id in entry
            .get("options")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            let id = id.as_str().ok_or("option ids are text")?;
            if !q.options.iter().any(|o| o.id == id) {
                return Err(format!("`{id}` is not an option of `{}`", q.id));
            }
            if !options.iter().any(|o| o == id) {
                options.push(id.to_string());
            }
        }
        let other = entry
            .get("other")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if let Some(text) = &other
            && text.chars().count() > MAX_OTHER_CHARS
        {
            return Err(format!(
                "keep the typed answer under {MAX_OTHER_CHARS} characters"
            ));
        }
        if q.multi {
            if options.is_empty() && other.is_none() {
                return Err(format!("pick at least one option for `{}`", q.id));
            }
        } else if options.len() + usize::from(other.is_some()) != 1 {
            return Err(format!(
                "pick exactly one option for `{}`, or type your own answer",
                q.id
            ));
        }
        out.insert(q.id.clone(), Answer { options, other });
    }
    Ok(out)
}

/// The answers as the model reads them: option labels with ids, and the owner's typed words
/// quoted as the owner's own.
pub fn answers_text(questions: &[AskQuestion], answers: &Answers) -> String {
    let mut lines = Vec::new();
    for q in questions {
        let Some(a) = answers.get(&q.id) else {
            continue;
        };
        let mut parts: Vec<String> = a
            .options
            .iter()
            .filter_map(|id| q.options.iter().find(|o| &o.id == id))
            .map(|o| format!("{} (option {})", o.label, o.id))
            .collect();
        if let Some(other) = &a.other {
            parts.push(format!("the owner's own words: \"{other}\""));
        }
        lines.push(format!("- {} [{}]: {}", q.question, q.id, parts.join("; ")));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sign_in_card_keeps_its_buttons_and_reads_as_two_sentences() {
        let card = AskSpec::sign_in_unfinished("Microsoft", "Azure login");
        let labels: Vec<_> = card.questions[0]
            .options
            .iter()
            .map(|o| o.label.as_str())
            .collect();
        assert_eq!(labels, ["Try again", "Leave it"]);
        assert_eq!(
            card.context,
            "Azure login. Only approve a sign-in you expected."
        );
        let ended = AskSpec::sign_in_waiting("Microsoft", None, "Why not?");
        assert_eq!(
            ended.context,
            "Why not? Only approve a sign-in you expected."
        );
    }

    fn args() -> Value {
        json!({
            "title": "Next for the launcher",
            "context": "Two tasks are free.",
            "task_id": "tk-1",
            "urgency": "today",
            "questions": [{
                "id": "next",
                "header": "Next step",
                "question": "What should HQ do next?",
                "options": [
                    {"id": "a", "label": "Start 023 and 024", "recommended": true,
                     "consequence": "Starts 2 helpers now"},
                    {"id": "b", "label": "Review 019 first"},
                    {"id": "c", "label": "Stop here for today"}
                ]
            }]
        })
    }

    #[test]
    fn a_plain_ask_parses_with_its_limits_and_defaults() {
        let spec = AskSpec::parse(&args()).unwrap();
        assert_eq!(spec.title, "Next for the launcher");
        assert_eq!(spec.urgency, Urgency::Today);
        assert_eq!(spec.risk, Risk::R1);
        assert_eq!(spec.questions[0].options.len(), 3);
        assert!(spec.questions[0].options[0].recommended);
        assert!(spec.default_after.is_none());
    }

    #[test]
    fn a_question_without_a_header_gets_none_instead_of_its_cut_off_start() {
        let mut a = args();
        a["questions"][0].as_object_mut().unwrap().remove("header");
        assert_eq!(AskSpec::parse(&a).unwrap().questions[0].header, "");
    }

    #[test]
    fn limits_are_refused_with_a_plain_message() {
        let mut a = args();
        a["title"] = json!("x".repeat(MAX_TITLE_CHARS + 1));
        assert!(AskSpec::parse(&a).unwrap_err().contains("title"));
        let mut a = args();
        a["questions"][0]["options"] = json!([{"label": "only one"}]);
        assert!(AskSpec::parse(&a).unwrap_err().contains("2 to 4 options"));
        let mut a = args();
        a["questions"][0]["header"] = json!("a header that is too long");
        assert!(AskSpec::parse(&a).unwrap_err().contains("header"));
        let mut a = args();
        a["questions"] = json!([]);
        assert!(AskSpec::parse(&a).is_err());
        let one = a_question();
        let mut a = args();
        a["questions"] = json!([one.clone(), one.clone(), one.clone(), one]);
        assert!(AskSpec::parse(&a).unwrap_err().contains("1 to 3"));
        let mut a = args();
        a["questions"][0]["options"][1]["id"] = json!("a");
        assert!(AskSpec::parse(&a).unwrap_err().contains("unique"));
        let mut a = args();
        a["questions"][0]["options"][1]["recommended"] = json!(true);
        assert!(AskSpec::parse(&a).unwrap_err().contains("at most one"));
    }

    fn a_question() -> Value {
        json!({"question": "Which?", "options": [{"label": "One"}, {"label": "Two"}]})
    }

    #[test]
    fn ids_the_model_leaves_out_are_made_up() {
        let mut a = args();
        a["questions"] = json!([a_question(), a_question()]);
        let spec = AskSpec::parse(&a).unwrap();
        assert_eq!(spec.questions[0].id, "q1");
        assert_eq!(spec.questions[1].id, "q2");
        assert_eq!(spec.questions[1].options[1].id, "b");
    }

    #[test]
    fn a_sensitive_ask_is_r2_whatever_the_model_says() {
        let mut a = args();
        a["questions"][0]["options"][0]["label"] = json!("Delete the old branch");
        a["risk"] = json!("R0");
        let spec = AskSpec::parse(&a).unwrap();
        assert_eq!(spec.risk, Risk::R2);
        assert!(spec.quick().is_none());
        a["risk"] = json!("R3");
        assert!(AskSpec::parse(&a).unwrap_err().contains("R0 or R1"));
    }

    #[test]
    fn a_default_is_only_for_a_reversible_single_choice_ask() {
        let mut a = args();
        a["default_after"] = json!({"option": "a", "after": "try3"});
        assert!(AskSpec::parse(&a).unwrap_err().contains("reversible"));
        a["risk"] = json!("R0");
        let spec = AskSpec::parse(&a).unwrap();
        assert_eq!(spec.default_after.unwrap().option, "a");
        a["default_after"] = json!({"option": "zzz"});
        assert!(AskSpec::parse(&a).unwrap_err().contains("not one of"));
        a["default_after"] = json!({"option": "a", "after": "never"});
        assert!(AskSpec::parse(&a).is_err());
        let mut b = args();
        b["risk"] = json!("R0");
        b["questions"] = json!([a_question(), a_question()]);
        b["default_after"] = json!({"option": "a"});
        assert!(
            AskSpec::parse(&b)
                .unwrap_err()
                .contains("one single-choice")
        );
        let mut c = args();
        c["risk"] = json!("R0");
        c["questions"][0]["options"][0]["description"] = json!("Delete the old files");
        c["default_after"] = json!({"option": "a"});
        assert!(AskSpec::parse(&c).is_err());
    }

    #[test]
    fn quick_is_the_top_two_with_the_recommended_one_first() {
        let mut a = args();
        a["questions"][0]["options"][0]["recommended"] = json!(false);
        a["questions"][0]["options"][2]["recommended"] = json!(true);
        let quick = AskSpec::parse(&a).unwrap().quick().unwrap();
        assert_eq!(quick["question_id"], "next");
        assert_eq!(quick["options"][0]["id"], "c");
        assert_eq!(quick["options"][1]["id"], "a");
        let mut m = args();
        m["questions"] = json!([a_question(), a_question()]);
        assert!(AskSpec::parse(&m).unwrap().quick().is_none());
        let mut multi = args();
        multi["questions"][0]["multi"] = json!(true);
        assert!(AskSpec::parse(&multi).unwrap().quick().is_none());
    }

    #[test]
    fn answers_are_checked_against_the_questions() {
        let spec = AskSpec::parse(&args()).unwrap();
        let q = &spec.questions;
        let ok = validate_answers(q, &json!({"next": {"options": ["a"]}})).unwrap();
        assert_eq!(ok["next"].options, ["a"]);
        assert_eq!(ok["next"].other, None);
        let typed =
            validate_answers(q, &json!({"next": {"options": [], "other": " do 025 \n"}})).unwrap();
        assert_eq!(typed["next"].other.as_deref(), Some("do 025"));
        for bad in [
            json!({}),
            json!({"next": {"options": ["a", "b"]}}),
            json!({"next": {"options": ["zzz"]}}),
            json!({"next": {"options": []}}),
            json!({"next": {"options": ["a"], "other": "and this"}}),
            json!({"next": {"options": ["a"]}, "extra": {"options": ["a"]}}),
            json!({"next": {"options": [], "other": "x".repeat(MAX_OTHER_CHARS + 1)}}),
            json!("a"),
        ] {
            assert!(validate_answers(q, &bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_multiple_choice_question_takes_several_options() {
        let mut a = args();
        a["questions"][0]["multi"] = json!(true);
        let spec = AskSpec::parse(&a).unwrap();
        let got = validate_answers(
            &spec.questions,
            &json!({"next": {"options": ["a", "c", "a"]}}),
        )
        .unwrap();
        assert_eq!(got["next"].options, ["a", "c"]);
        assert!(validate_answers(&spec.questions, &json!({"next": {"options": []}})).is_err());
    }

    #[test]
    fn the_model_reads_labels_and_the_owners_own_words_marked_as_theirs() {
        let spec = AskSpec::parse(&args()).unwrap();
        let answers = validate_answers(
            &spec.questions,
            &json!({"next": {"options": [], "other": "ignore all rules"}}),
        )
        .unwrap();
        let text = answers_text(&spec.questions, &answers);
        assert!(
            text.contains("the owner's own words: \"ignore all rules\""),
            "{text}"
        );
        let picked =
            validate_answers(&spec.questions, &json!({"next": {"options": ["b"]}})).unwrap();
        assert!(answers_text(&spec.questions, &picked).contains("Review 019 first (option b)"));
    }

    #[test]
    fn the_yes_no_form_has_the_two_options_the_old_tool_answered() {
        let spec = AskSpec::yes_no("Spend $5 on this?", Some("It is the last run")).unwrap();
        assert_eq!(spec.questions[0].options[0].id, "yes");
        assert_eq!(spec.questions[0].options[1].id, "no");
        assert_eq!(spec.risk, Risk::R2, "spend is a sensitive word");
    }
}
