//! The part of a talk about a plan: when one begins, and its notes. The front voice's model writes
//! the notes too, whenever it has nothing to answer, so the person never waits for them.

use super::*;
use crate::plan::{self, Begin};

const WHAT_PLAN: &str = "Good. What are we planning, and what should it solve?";
/// A person who thinks says nothing for a while, so the microphone stays open this many times longer.
const LONGER: u32 = 3;
/// Letters of the talk the front voice is reminded of while planning.
const REMEMBERED_FOR_PLAN: usize = 12_000;
/// Letters of what was said that go into the notes at once, newest first.
const NOTED_AT_ONCE: usize = 12_000;
const POINTS_ON_CARD: usize = 4;

#[derive(Default)]
pub(super) struct Planning {
    pub(super) on: bool,
    plan: Plan,
    /// The last line the notes know of.
    upto: u64,
    writing: Option<JoinHandle<()>>,
}

impl Drop for Planning {
    fn drop(&mut self) {
        self.stop_writing();
    }
}

impl Planning {
    pub(super) fn remembers(&self) -> usize {
        if self.on {
            REMEMBERED_FOR_PLAN
        } else {
            REMEMBERED
        }
    }

    /// The notes, for right before what the person says.
    pub(super) fn reminder(&self) -> Option<Message> {
        (self.on && !self.plan.is_empty()).then(|| plan::reminder(&self.plan))
    }

    fn stop_writing(&mut self) {
        if let Some(task) = self.writing.take() {
            task.abort();
        }
    }

    /// What was said after the notes were last written, and the last line of it. Nothing when the
    /// person has not said anything since.
    fn since(&self, kept: &[Line], read_out: &[u64]) -> Option<(String, u64)> {
        let first = kept
            .iter()
            .position(|l| l.n > self.upto && l.who == Who::Owner)?;
        // With the line before it, which may be the question they answer.
        let lines = told_lines(&kept[first.saturating_sub(1)..], read_out);
        let mut room = NOTED_AT_ONCE;
        let from = lines
            .iter()
            .rposition(|l| {
                let full = l.len() > room;
                room = room.saturating_sub(l.len());
                full
            })
            .map_or(0, |at| at + 1);
        Some((lines[from..].join("\n"), kept.last()?.n))
    }

    /// What the talk came to, and the last notes of its plan when there is one.
    pub(super) async fn sum_up(
        mut self,
        model: Arc<dyn FrontModel>,
        kept: &[Line],
        read_out: &[u64],
    ) -> (Summary, Option<Plan>) {
        self.stop_writing();
        if self.on
            && let Some((since, _)) = self.since(kept, read_out)
            && let Some(plan) = write_plan(model.clone(), self.plan.clone(), since).await
        {
            self.plan = plan;
        }
        if self.plan.is_empty() {
            return (sum_up(model, kept, read_out).await, None);
        }
        let plan = std::mem::take(&mut self.plan);
        let some = |points: &[String]| points.iter().take(POINTS_ON_CARD).cloned().collect();
        let summary = Summary {
            decided: some(&plan.decided),
            open: some(&plan.open),
        };
        (summary, Some(plan))
    }
}

/// The notes brought up to date, or nothing when the model did not manage it in time.
async fn write_plan(model: Arc<dyn FrontModel>, so_far: Plan, since: String) -> Option<Plan> {
    let written = all_of(&model, plan::ask(&so_far, &since));
    match timeout(SUMMARY_WITHIN, written).await {
        Ok(Ok(text)) => Some(plan::updated(&so_far, &since, &text)),
        _ => None,
    }
}

async fn all_of(model: &Arc<dyn FrontModel>, messages: Vec<Message>) -> Result<String> {
    let mut stream = model.write(messages).await?;
    let mut text = String::new();
    while let Some(more) = stream.next().await {
        text.push_str(&more?);
    }
    Ok(text)
}

impl Talk {
    pub(super) fn silent_for(&self) -> Duration {
        let longer = if self.planning.on { LONGER } else { 1 };
        self.setup.silent_for * longer.max(self.line.longer())
    }

    /// Begins a plan when `text` asks for it. True when it is to go on with one of an earlier talk,
    /// which is still to be found.
    pub(super) fn may_begin_plan(&mut self, text: &str) -> bool {
        if self.planning.on {
            return false;
        }
        let Some(begin) = plan::begins(text) else {
            return false;
        };
        self.set_planning(true);
        match begin {
            Begin::Again => self.planning.plan.is_empty(),
            Begin::New(about) => {
                self.look_ahead(about);
                false
            }
        }
    }

    pub(super) fn plan_pressed(&mut self, on: bool) {
        self.touched();
        if on != self.planning.on {
            self.set_planning(on);
            if on && self.planning.plan.is_empty() {
                self.news.push_back(Tell::Line(WHAT_PLAN.into()));
            }
        }
    }

    fn set_planning(&mut self, on: bool) {
        self.planning.on = on;
        if on {
            // What was said before the plan is not part of it, but may lead up to it.
            self.planning.upto = self.lines;
        } else {
            self.planning.stop_writing();
        }
        let _ = self.voice.send(Command::Patient { on });
        self.show_plan();
    }

    fn show_plan(&self) {
        self.shown(Shown::Plan {
            on: self.planning.on,
            plan: self.planning.plan.clone(),
        });
    }

    /// Finds what HQ has about the plan while the first words are said, so the next answers know it.
    fn look_ahead(&self, words: String) {
        if !has_words(&words) {
            return;
        }
        let (desk, back) = (self.desk.clone(), self.back.clone());
        tokio::spawn(async move {
            if let Ok(Ok(what)) = timeout(LOOK_WITHIN, desk.look(&words)).await
                && has_words(&what)
            {
                let what = what.chars().take(FOUND).collect();
                let _ = back.send(Back::Found { words, what });
            }
        });
    }

    pub(super) fn go_on_with(&mut self, plan: Option<Plan>) {
        if let Some(plan) = plan {
            self.planning.plan = plan;
            self.show_plan();
        }
    }

    /// An answer is to be written, and a model that does one thing at a time does that.
    pub(super) fn make_way(&mut self) {
        if !self.model.does_two_things() {
            self.planning.stop_writing();
        }
    }

    /// Brings the notes up to date, now that nobody waits for an answer.
    pub(super) fn write_notes(&mut self) {
        let writing = self.planning.writing.as_ref();
        if !self.planning.on || self.leaving || writing.is_some_and(|w| !w.is_finished()) {
            return;
        }
        let Some((since, upto)) = self.planning.since(&self.kept, &self.read_out) else {
            return;
        };
        let (model, back) = (self.model.clone(), self.back.clone());
        let so_far = self.planning.plan.clone();
        self.planning.writing = Some(tokio::spawn(async move {
            let plan = write_plan(model, so_far, since).await;
            let _ = back.send(Back::Noted { upto, plan });
        }));
    }

    pub(super) fn noted(&mut self, upto: u64, plan: Option<Plan>) {
        self.planning.writing = None;
        let Some(plan) = plan else { return };
        self.planning.upto = upto;
        if plan != self.planning.plan {
            self.planning.plan = plan.clone();
            self.show_plan();
            let _ = self.errands.send(Errand::Note(plan));
        }
        // More may have been said meanwhile.
        if self.answer.is_none() {
            self.write_notes();
        }
    }
}

/// The talk in lines, for whoever sums it up.
fn told_lines(kept: &[Line], read_out: &[u64]) -> Vec<String> {
    kept.iter()
        .map(|l| {
            let who = match l.who {
                Who::Owner => "Owner",
                Who::Hq => "HQ",
            };
            if read_out.contains(&l.n) {
                return format!("{who}: (named something that was waiting for them)");
            }
            format!("{who}: {}", l.text)
        })
        .collect()
}

async fn sum_up(model: Arc<dyn FrontModel>, kept: &[Line], read_out: &[u64]) -> Summary {
    // Hardly anything can have been decided in one line and its answer.
    if kept.iter().filter(|l| l.who == Who::Owner).count() < 2 {
        return Summary::default();
    }
    let lines = told_lines(kept, read_out).join("\n");
    let written = all_of(&model, front::ask_for_summary(&lines));
    match timeout(SUMMARY_WITHIN, written).await {
        Ok(Ok(text)) => front::summary(&text),
        _ => Summary::default(),
    }
}
