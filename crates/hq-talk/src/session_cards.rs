//! The part of a talk about what waits in HQ for the person: naming it, taking an answer to a
//! question, and turning something down. A yes to anything else is a tap and never comes by here.

use super::*;
use crate::cards::{self, Card, Question};
use crate::words::spoken;

const NOTHING_WAITS: &str = "Nothing is waiting for you.";
const STAYS: &str = "Okay, it stays in HQ.";
const DECLINING: &str = "Okay, I'll turn that down.";
const WHICH_ONE: &str = "There is more than one. Use Decline on the one you mean.";
const NOT_FROM_HERE: &str = "I can't turn that one down from here. Do it in HQ.";
const NOTHING_NAMED: &str = "There's nothing of mine to turn down right now.";
const NOT_ANSWERED: &str = "That didn't reach HQ. Please answer it on your screen.";
/// What has gone to HQ is not taken back, so a later "scratch that" is told so.
pub(super) const TOO_LATE: &str =
    "That has already gone to HQ. Tell me what you want instead and I'll pass it on.";
/// After this many things they said, what HQ named is no longer what they are talking about.
const NAMED_FOR: u8 = 3;

/// What HQ has named of what waits, and what it still means to.
#[derive(Default)]
pub(super) struct Naming {
    /// Everything that waits, as HQ last told. Nothing until it has.
    pub(super) all: Option<Vec<Card>>,
    /// Those that came up during the talk and were already lined up to be mentioned.
    mentioned: Vec<String>,
    /// What the last thing said about cards was about.
    named: Vec<String>,
    also: Vec<String>,
    /// What the person has said since then.
    since: u8,
    /// HQ has said nothing else since, so a bare "yes" or "cancel that" is about it.
    fresh: bool,
    /// Those still to go through.
    rest: Vec<String>,
}

/// What a reply that names cards leaves behind once it is heard.
#[derive(Debug, Clone, Default)]
pub(super) struct Names {
    /// What the last of it was about.
    ids: Vec<String>,
    /// Named before that, in the same breath.
    also: Vec<String>,
    rest: Vec<String>,
}

impl Naming {
    fn card(&self, id: &str) -> Option<&Card> {
        self.all.iter().flatten().find(|c| c.id == id)
    }

    /// The one card that was named last, while they may still be talking about it.
    fn named(&self) -> Option<&Card> {
        match self.named.as_slice() {
            [id] if self.since <= NAMED_FOR => self.card(id),
            _ => None,
        }
    }

    pub(super) fn asked(&self) -> Option<&Question> {
        self.named()?.question.as_ref()
    }

    pub(super) fn waiting(&self) -> &[Card] {
        self.all.as_deref().unwrap_or_default()
    }

    /// HQ was heard. `names` when it was about cards.
    pub(super) fn heard(&mut self, names: Option<Names>, answers_them: bool) {
        self.fresh = names.is_some();
        match names {
            Some(names) => {
                self.named = names.ids;
                self.also = names.also;
                self.rest = names.rest;
                self.since = 0;
            }
            None if answers_them => self.since = self.since.saturating_add(1),
            None => {}
        }
    }

    pub(super) fn gone(&mut self, id: &str) {
        if let Some(all) = &mut self.all {
            all.retain(|c| c.id != id);
        }
        self.named.retain(|n| n != id);
        self.also.retain(|n| n != id);
        self.rest.retain(|n| n != id);
    }
}

impl Talk {
    pub(super) fn show_waiting(&self) {
        self.shown(Shown::Waiting {
            cards: self.cards.waiting().to_vec(),
            named: [self.cards.also.as_slice(), &self.cards.named].concat(),
        });
    }

    /// What waits has changed. What came up during the talk is mentioned once, in the next quiet.
    pub(super) fn waiting(&mut self, now: Vec<Card>) {
        let there = |id: &String| now.iter().any(|c| c.id == *id);
        self.cards.named.retain(there);
        self.cards.also.retain(there);
        self.cards.rest.retain(there);
        let new: Vec<String> = now
            .iter()
            .filter(|c| c.new && !self.cards.mentioned.contains(&c.id))
            .map(|c| c.id.clone())
            .collect();
        self.cards.mentioned.extend(new.iter().cloned());
        self.cards.all = Some(now);
        self.show_waiting();
        if !new.is_empty() {
            self.mention(new);
        }
    }

    /// Lines cards up to be named, all in one go.
    fn mention(&mut self, ids: Vec<String>) {
        for tell in &mut self.news {
            if let Tell::Cards(lined_up) = tell {
                lined_up.retain(|id| !ids.contains(id));
                lined_up.extend(ids);
                return;
            }
        }
        self.news.push_back(Tell::Cards(ids));
    }

    /// The words that name `ids`, and what they leave behind. Those that need a tap are named
    /// together, then one question is asked. Nothing when none of them waits any more.
    pub(super) fn name(&self, ids: &[String]) -> Option<(String, Names)> {
        let waiting = ids.iter().filter_map(|id| self.cards.card(id));
        let (questions, taps): (Vec<&Card>, Vec<&Card>) =
            waiting.partition(|c| c.question.is_some());
        let mut said = Vec::new();
        let mut names = Names::default();
        if !taps.is_empty() {
            let titles: Vec<&str> = taps.iter().map(|c| c.title.as_str()).collect();
            said.push(cards::taps_aloud(&titles));
            names.ids = taps.iter().map(|c| c.id.clone()).collect();
        }
        if let Some((first, rest)) = questions.split_first() {
            said.extend(first.question.as_ref().map(cards::question_aloud));
            names.also = std::mem::replace(&mut names.ids, vec![first.id.clone()]);
            names.rest = rest.iter().map(|c| c.id.clone()).collect();
        }
        (!said.is_empty()).then(|| (said.join(" "), names))
    }

    /// Answers with a line of our own, and does `then` once it is heard.
    fn reply_with(&mut self, reply: u64, text: String, line: &str, then: Option<Do>) {
        self.begin(reply, Some(text), None);
        if let Some(answer) = &mut self.answer {
            answer.then = then;
        }
        self.say(reply, line);
        self.over(reply);
    }

    /// Names `ids` in reply to `text`, or says `none`.
    fn name_in_reply(&mut self, reply: u64, text: String, ids: &[String], none: &str) {
        let Some((line, names)) = self.name(ids) else {
            self.reply_with(reply, text, none, None);
            return;
        };
        self.begin(reply, Some(text), None);
        if let Some(answer) = &mut self.answer {
            answer.names = Some(names);
        }
        self.say(reply, &line);
        self.over(reply);
    }

    /// Takes `text` when it is about what waits. True when it was.
    pub(super) fn about_cards(&mut self, reply: u64, text: &str, order: Option<Order>) -> bool {
        let fresh = self.cards.fresh;
        let named = self.cards.named().cloned();
        let was_named = !self.cards.named.is_empty() && self.cards.since <= NAMED_FOR;
        let text = text.to_string();
        // Straight after HQ named one thing, "cancel that" and a plain no are about it.
        let no_to_it = fresh
            && named.as_ref().is_some_and(|c| {
                order == Some(Order::Scratch) && c.declines
                    || c.question.is_none() && cards::says_no(&text)
            });
        match order {
            Some(Order::Waiting) if self.cards.all.is_some() => {
                let all: Vec<String> = self.cards.waiting().iter().map(|c| c.id.clone()).collect();
                self.name_in_reply(reply, text, &all, NOTHING_WAITS);
                true
            }
            Some(Order::Later) if was_named => {
                let rest = self.cards.rest.clone();
                self.name_in_reply(reply, text, &rest, STAYS);
                true
            }
            Some(Order::Again) if named.as_ref().is_some_and(|c| c.question.is_some()) => {
                let rest = self.cards.named.iter().chain(&self.cards.rest);
                let ids: Vec<String> = rest.cloned().collect();
                self.name_in_reply(reply, text, &ids, NOTHING_WAITS);
                true
            }
            _ if no_to_it || order == Some(Order::Decline) => {
                let (line, then) = match &named {
                    Some(card) if card.declines => {
                        let id = card.id.clone();
                        (DECLINING, Some(Do::Decline(id)))
                    }
                    Some(_) => (NOT_FROM_HERE, None),
                    None if was_named => (WHICH_ONE, None),
                    // Nothing was named, so these words are about something else.
                    None if self.cards.all.is_none() => return false,
                    None => (NOTHING_NAMED, None),
                };
                self.reply_with(reply, text, line, then);
                true
            }
            None if fresh => {
                let picked = named.as_ref().and_then(|card| {
                    let options = &card.question.as_ref()?.options;
                    let at = cards::pick(&text, options)?;
                    Some((card.id.clone(), options[at].label.clone()))
                });
                let Some((id, label)) = picked else {
                    return false;
                };
                if self.off_record {
                    self.reply_with(reply, text, OFF_RECORD, None);
                } else {
                    let label = label.trim_end_matches(['.', '!', '?']);
                    let line =
                        if label.eq_ignore_ascii_case("yes") || label.eq_ignore_ascii_case("no") {
                            format!("Okay, I'll pass on your {}.", spoken(label).to_lowercase())
                        } else {
                            format!("Okay: {label}.")
                        };
                    self.reply_with(reply, text, &line, Some(Do::Answer(id)));
                }
                true
            }
            _ => false,
        }
    }

    /// The front voice took what they said as the answer to the question HQ asked. Without one it
    /// is passed on like any other work: HQ gets their words either way.
    pub(super) fn answer_by_front(&self) -> Do {
        match self.cards.named().filter(|c| c.question.is_some()) {
            Some(card) => Do::Answer(card.id.clone()),
            None => Do::Hand,
        }
    }

    /// They pressed an option or Decline.
    pub(super) fn pressed(&mut self, card: &str, errand: Errand) {
        self.touched();
        let about_it = self.answer.as_ref().is_some_and(|a| {
            a.names
                .as_ref()
                .is_some_and(|n| n.ids.iter().any(|i| i == card))
        });
        if about_it {
            self.stop_speaking();
        }
        let _ = self.errands.send(errand);
    }

    /// An answer or a no has reached HQ, or has not.
    pub(super) fn settled(&mut self, card: String, went: Result<()>) {
        if let Err(e) = went {
            tracing::warn!(error = %e, "a card was not answered");
            self.shown(Shown::Note {
                note: Slip::NotHanded,
            });
            self.news.push_back(Tell::Line(NOT_ANSWERED.to_string()));
            return;
        }
        self.cards.gone(&card);
        self.show_waiting();
        // They were going through what waits, so the next one follows by itself.
        let rest = std::mem::take(&mut self.cards.rest);
        if !rest.is_empty() {
            self.mention(rest);
        }
    }
}
