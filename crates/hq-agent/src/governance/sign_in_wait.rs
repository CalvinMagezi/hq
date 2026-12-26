//! `sign_in_wait`: work HQ drives has reached a sign-in that needs the owner's phone (a number to
//! enter in an authenticator app, or a Yes to tap). HQ reads the page itself, puts the number on a
//! card the owner's phone shows large, watches the page and returns when it moves on, so the job
//! carries on with nobody at the computer.
//!
//! The card is an `ask_owner` card ("Send a new one" or "Stop"). An answer approves nothing: the
//! sign-in is approved in the owner's authenticator, never in HQ. A request that runs out leaves a
//! parked card with no number, and only the owner's tap on it asks the page for a new one.
//!
//! The number is read only from the sign-in pages in `hq_core::sign_in_prompt`, and it goes to
//! the card alone: not to the model, a title, a push or a watch.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use hq_core::ask::{AskSpec, SIGN_IN_AGAIN, SIGN_IN_STOP};
use hq_core::sign_in_prompt::PageSignIn;
use hq_core::types::ToolResult;
use hq_db::Database;
use hq_db::owner_asks::{Ask, AskState};
use hq_tools::browser::Seen;
use serde_json::{Value, json};

use super::ask_owner::AskOwnerTool;
use super::owner_approval::APPROVAL_POLL;
use crate::tools::AgentTool;

pub const SIGN_IN_WAIT_TOOL: &str = "sign_in_wait";

const DESCRIPTION: &str = "A sign-in HQ started waits for the owner's phone: a number to enter in an authenticator app, or a Yes to tap \
(two-factor, MFA, `az login`, `gcloud auth login`). Call this once the page asking for it is open in the owner's Chrome. \
HQ reads the number from the Microsoft, Google or GitHub page, shows it large on the owner's phone, waits, and returns \
when the page moves on, so you carry on without asking them anything. Do not write the number in your reply: the card \
carries it. For any other site use ask_owner.";

/// How often the page is looked at, and how long each part of the wait lasts.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    pub poll: Duration,
    /// How long a page that has not asked for the phone yet is given to do so.
    pub appear: Duration,
    /// How long one request is waited for. A provider drops its own request well before this.
    pub answer: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            poll: Duration::from_secs(2),
            appear: Duration::from_secs(12),
            answer: Duration::from_secs(240),
        }
    }
}

/// Looks without a sign-in prompt, one after another, before the page counts as moved on.
const MOVED_ON_AFTER: u32 = 2;
/// Failed looks in a row before the computer counts as out of reach.
const GIVE_UP_AFTER: u32 = 5;
/// A live card lapses by itself this long after its wait would have ended.
const CARD_GRACE_SECS: i64 = 60;
const MAX_WHY_CHARS: usize = 200;

/// Adds `sign_in_wait` beside the browser: where HQ drives the owner's Chrome and can reach them
/// with a card, it can also wait for a sign-in that needs their phone.
pub(crate) fn add_to(
    tools: &mut Vec<Box<dyn AgentTool>>,
    approval: &Arc<super::owner_approval::OwnerApproval>,
    taint: &super::TaintTracker,
) {
    if tools.iter().any(|t| t.name() == hq_tools::browser::TOOL) {
        let asks = AskOwnerTool::new(approval.clone(), taint.clone());
        tools.push(Box::new(SignInWaitTool::new(asks)));
    }
}

/// The page being signed in on. A trait so the wait is testable without a browser.
#[async_trait]
pub trait SignInPages: Send + Sync {
    /// Looks at the page. The first call writes which tab it chose into `args`.
    async fn look(&self, args: &mut Value) -> Result<Seen, String>;
}

struct OwnersChrome;

#[async_trait]
impl SignInPages for OwnersChrome {
    async fn look(&self, args: &mut Value) -> Result<Seen, String> {
        hq_tools::browser::look_at_sign_in(args)
            .await
            .map_err(|e| e.to_string())
    }
}

/// A card that is up while the call waits. Dropped with the call (the owner stopped the reply), it
/// takes the card with it, so no number is left on the phone.
struct LiveCard {
    db: Arc<Database>,
    approval: Arc<super::owner_approval::OwnerApproval>,
    ask: Ask,
    number: Option<String>,
    why_closed: &'static str,
}

impl Drop for LiveCard {
    fn drop(&mut self) {
        // The slot first: closing a card settles what is parked behind it, and this call is not.
        super::parked::unreserve(&self.approval, &self.ask.dedup_key);
        if let Err(e) =
            hq_db::card_withdraw::withdraw_key(&self.db, &self.ask.dedup_key, self.why_closed)
        {
            tracing::warn!(%e, "sign-in wait: closing the card failed");
        }
    }
}

pub struct SignInWaitTool {
    asks: AskOwnerTool,
    pages: Box<dyn SignInPages>,
    timing: Timing,
}

impl SignInWaitTool {
    pub fn new(asks: AskOwnerTool) -> Self {
        Self::with_pages(asks, Box::new(OwnersChrome), Timing::default())
    }

    pub fn with_pages(asks: AskOwnerTool, pages: Box<dyn SignInPages>, timing: Timing) -> Self {
        Self {
            asks,
            pages,
            timing,
        }
    }

    /// Looks until the page asks for the phone, refuses it, or has had long enough.
    async fn first_prompt(
        &self,
        args: &mut Value,
    ) -> Result<Option<(&'static str, PageSignIn)>, String> {
        let deadline = tokio::time::Instant::now() + self.timing.appear;
        loop {
            if let Seen::SignIn { site, state } = self.pages.look(args).await?
                && state != PageSignIn::Nothing
            {
                return Ok(Some((site, state)));
            }
            if tokio::time::Instant::now() >= deadline {
                return Ok(None);
            }
            tokio::time::sleep(self.timing.poll).await;
        }
    }

    fn show(&self, site: &str, number: Option<String>, why: &str) -> Result<LiveCard, String> {
        let spec = AskSpec::sign_in_waiting(site, number.as_deref(), why);
        let lasts = self.timing.answer.as_secs() as i64 + CARD_GRACE_SECS;
        let until = chrono::Utc::now() + chrono::Duration::seconds(lasts);
        let spec_json = serde_json::to_value(&spec).map_err(|e| e.to_string())?;
        let ask = self.asks.raise_reserved(&spec, &spec_json, Some(until))?;
        Ok(LiveCard {
            db: self.asks.approval().db.clone(),
            approval: self.asks.approval().clone(),
            ask,
            number,
            why_closed: "the reply that was waiting for it stopped",
        })
    }

    /// Leaves a card with no number for the owner to ask again from, and says so to the model.
    async fn unfinished(&self, site: &str, why: &str, what: &str) -> Result<Value, String> {
        let spec = AskSpec::sign_in_unfinished(site, why);
        let (ask, _, body) = self.asks.ask(&spec, Some(0)).await?;
        // A chat nothing can resume (a relay chat) reads the answer itself.
        let next = if body["status"] == "waiting" {
            "HQ left a card for the owner with Try again and Leave it. Read their answer later with ask_owner action check and this ask_id. Do not ask the page for a new request before they say to try again."
        } else {
            "HQ left a card on the owner's phone with Try again and Leave it. Do not ask the page for a new request until they tap Try again: a new turn then starts with their answer, and you press the page's link that sends one (browser act) and call sign_in_wait again. Carry on with every part of the job that does not need this sign-in, and say in a few words that it waits."
        };
        Ok(json!({
            "status": "parked",
            "ask_id": ask.id,
            "what_happened": what,
            "next": next,
        }))
    }

    /// What the owner's answer on the card means for the call.
    fn answered(&self, id: &str) -> Result<Option<Value>, String> {
        let (ask, state) = self.asks.read(id)?;
        let stopped = || {
            json!({
                "status": "stopped",
                "next": "The owner stopped this sign-in. Do not try it again or look for another way in. Carry on with what does not need it and say what is left undone.",
            })
        };
        Ok(match state {
            AskState::Waiting => None,
            AskState::Declined | AskState::Expired => Some(stopped()),
            AskState::Answered => {
                let answers: hq_core::ask::Answers = ask
                    .answers_json
                    .as_deref()
                    .and_then(|j| serde_json::from_str(j).ok())
                    .unwrap_or_default();
                let answer = answers.values().next().cloned().unwrap_or_default();
                let picked = |id: &str| answer.options.iter().any(|o| o == id);
                Some(if picked(SIGN_IN_AGAIN) {
                    json!({
                        "status": "send_again",
                        "next": "The owner wants a new request. Press the page's link that sends one (browser act), then call sign_in_wait again.",
                    })
                } else if picked(SIGN_IN_STOP) {
                    stopped()
                } else {
                    json!({
                        "status": "owner_said",
                        "text": answer.other,
                        "next": "These are the owner's own words about the sign-in. Follow them.",
                    })
                })
            }
        })
    }

    pub async fn call(&self, args: &Value) -> Result<Value, String> {
        let why: String = args
            .get("why")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or("give `why`: a few words on what you are signing in for, which the owner reads")?
            .chars()
            .take(MAX_WHY_CHARS)
            .collect();
        let mut page = args.clone();
        let Some((site, state)) = self.first_prompt(&mut page).await? else {
            return Ok(json!({
                "status": "no_prompt",
                "next": "No sign-in page in that tab is asking for the owner's phone. Look at the page: it may have moved on already, or it wants something else.",
            }));
        };
        let number = match state {
            PageSignIn::Waiting { number } => number,
            _ => {
                return self
                    .unfinished(
                        site,
                        &why,
                        "The request on the page had already been turned down or had run out.",
                    )
                    .await;
            }
        };
        if self.asks.approval().walking_away().is_some() {
            return self
                .unfinished(
                    site,
                    &why,
                    "The owner is away and asked not to be disturbed.",
                )
                .await;
        }
        let mut card = self.show(site, number, &why)?;
        let deadline = tokio::time::Instant::now() + self.timing.answer;
        let (mut moved_on, mut failed_looks) = (0, 0);
        while tokio::time::Instant::now() < deadline {
            let bell = super::owner_approval::answer_bell().notified();
            tokio::select! {
                () = bell => {}
                () = tokio::time::sleep(self.timing.poll.max(APPROVAL_POLL)) => {}
            }
            if let Some(reply) = self.answered(&card.ask.id)? {
                card.why_closed = "you answered it";
                return Ok(reply);
            }
            match self.pages.look(&mut page).await {
                Ok(Seen::SignIn {
                    state: PageSignIn::Waiting { number },
                    ..
                }) => {
                    (moved_on, failed_looks) = (0, 0);
                    if number.is_some() && number != card.number {
                        card.why_closed = "the page showed a new number";
                        drop(card);
                        card = self.show(site, number, &why)?;
                    }
                }
                Ok(Seen::SignIn {
                    state: PageSignIn::Failed,
                    ..
                }) => {
                    card.why_closed = "the request ran out or was turned down";
                    drop(card);
                    return self
                        .unfinished(
                            site,
                            &why,
                            "The page says the request was turned down or ran out of time.",
                        )
                        .await;
                }
                Ok(Seen::SignIn {
                    state: PageSignIn::Nothing,
                    ..
                })
                | Ok(Seen::Gone) => {
                    failed_looks = 0;
                    moved_on += 1;
                    if moved_on >= MOVED_ON_AFTER {
                        card.why_closed = "the sign-in page moved on";
                        return Ok(json!({
                            "status": "moved_on",
                            "next": "The page no longer asks for the owner's phone. Check that it signed in (look at the page, or the command that was waiting), then carry on with the job without asking them.",
                        }));
                    }
                }
                Err(e) => {
                    failed_looks += 1;
                    if failed_looks >= GIVE_UP_AFTER {
                        card.why_closed = "HQ could no longer see the page";
                        drop(card);
                        return self
                            .unfinished(
                                site,
                                &why,
                                &format!("HQ could no longer see the page: {e}"),
                            )
                            .await;
                    }
                }
            }
        }
        card.why_closed = "nothing happened in time";
        drop(card);
        self.unfinished(site, &why, "Nothing happened on the page in time.")
            .await
    }
}

fn parameters() -> Value {
    json!({
        "type": "object",
        "properties": {
            "why": {"type": "string", "description": "A few words on what you are signing in for, e.g. \"Azure login to deploy the API.\" The owner reads this on their phone."},
            "host": {"type": "string", "description": "The computer whose Chrome shows the page. Needed only when Chrome is on more than one."},
            "profile": {"type": "string", "description": "The Chrome profile. Needed only when more than one is connected."},
            "tab_id": {"type": "integer", "description": "The tab from `browser tabs`. Left out: the sign-in tab."}
        },
        "required": ["why"]
    })
}

#[async_trait]
impl AgentTool for SignInWaitTool {
    fn name(&self) -> &str {
        SIGN_IN_WAIT_TOOL
    }

    fn description(&self) -> &str {
        DESCRIPTION
    }

    fn search_hint(&self) -> &str {
        "sign-in approval on the owner's phone: number to enter, authenticator, two-factor, MFA, az login"
    }

    fn parameters(&self) -> Value {
        parameters()
    }

    // It reads the owner's own Chrome, like `browser`.
    fn requires_live_user_turn(&self) -> bool {
        true
    }

    async fn execute(&self, _id: &str, args: Value) -> Result<ToolResult> {
        let text = match self.call(&args).await {
            Ok(v) => v.to_string(),
            Err(e) => e,
        };
        Ok(crate::coding::text_result(text))
    }
}

#[cfg(test)]
#[path = "sign_in_wait_tests.rs"]
mod tests;
