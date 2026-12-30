//! When the line to the model is gone: the person is told once, what they asked is kept, and it is
//! answered when the line is back. Hearing, speaking and saving go on without it.

use super::*;

const GONE: &str = "The connection is gone. I've kept that, and I'll answer when it's back.";
const STILL_GONE: &str = "Still no connection. I've kept that too.";
const KEPT: &str = "Kept.";
/// The microphone stays open this many times longer while an answer waits for the line.
const LONGER: u32 = 3;

/// What stands between the talk and its model.
#[derive(Default)]
pub(super) struct ModelLine {
    /// Questions that got no answer because of it.
    owed: usize,
    /// Looks out for the line.
    lookout: Option<JoinHandle<()>>,
}

impl Drop for ModelLine {
    fn drop(&mut self) {
        if let Some(lookout) = &self.lookout {
            lookout.abort();
        }
    }
}

impl ModelLine {
    pub(super) fn longer(&self) -> u32 {
        if self.owed > 0 { LONGER } else { 1 }
    }

    /// For right before what the person says now.
    pub(super) fn reminder(&self) -> Option<Message> {
        (self.owed > 0).then(front::owed_too)
    }
}

impl Talk {
    /// Answer `reply` did not come through. What it was about waits for the line.
    pub(super) fn line_gone(&mut self, reply: u64) {
        if !self.is_answering(reply) {
            return;
        }
        let line = match self.line.owed {
            0 => GONE,
            1 => STILL_GONE,
            _ => KEPT,
        };
        self.line.owed += 1;
        self.say(reply, line);
        if let Some(answer) = &mut self.answer {
            answer.aside = Some(line);
        }
        if self.line.lookout.is_none() {
            let (model, back) = (self.model.clone(), self.back.clone());
            self.line.lookout = Some(tokio::spawn(async move {
                model.back().await;
                let _ = back.send(Back::Reached);
            }));
        }
    }

    pub(super) fn line_back(&mut self) {
        self.line.lookout = None;
        if self.line.owed > 0 && !self.news.iter().any(|t| matches!(t, Tell::Owed)) {
            self.news.push_front(Tell::Owed);
        }
    }

    /// Answer `reply` came through, and it knew what was still owed.
    pub(super) fn line_held(&mut self, reply: u64) {
        let owing = |a: &Answer| {
            a.reply == reply && (a.asked.is_some() || matches!(a.news, Some(Tell::Owed)))
        };
        if self.line.owed > 0 && self.answer.as_ref().is_some_and(owing) {
            self.line.owed = 0;
            self.news.retain(|t| !matches!(t, Tell::Owed));
        }
    }

    /// Answers what was asked while the line was gone.
    pub(super) fn pay_back(&mut self, reply: u64) {
        let mut messages = self.messages();
        messages.push(front::line_back());
        self.write_or(reply, messages, MOST_LOOKS, NO_ANSWER.into(), None, None);
    }
}
