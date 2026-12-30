//! One talk, from the first word to the card it leaves in the chat.
//!
//! It hears through [`Event`]s, speaks through [`Command`]s, thinks with a [`FrontModel`] and
//! reaches HQ through a [`Desk`]. It keeps no sound and opens no connection of its own.
//!
//! Nothing the person says is acted on until HQ's answer to it is heard: until then they may go on,
//! and then it was not the end of what they had to say.

use crate::cards::Card;
use crate::front::{self, Message, Piece, Reader, Role, Summary};
use crate::plan::{self, Plan};
use crate::timing::Timing;
use crate::wire::{Command, Event, Listening, OWN_REPLIES_FROM, Trouble, Waits};
use crate::words::{Order, has_words, order, ready};
use anyhow::Result;
use async_trait::async_trait;
use futures::StreamExt;
use futures::stream::BoxStream;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep_until, timeout};

/// The quick model that talks. It must be one that runs on the person's own computers.
#[async_trait]
pub trait FrontModel: Send + Sync {
    /// Writes an answer to `messages`, a little at a time.
    async fn write(&self, messages: Vec<Message>) -> Result<BoxStream<'static, Result<String>>>;

    /// Gets ready to answer, so the first answer of a talk is not a slow one.
    async fn warm(&self, _known: &str) -> Result<()> {
        Ok(())
    }

    /// Whether it can write notes while it answers. One that cannot stops the notes for the answer.
    fn does_two_things(&self) -> bool {
        false
    }
}

/// HQ's own side of the talk: its record, what it knows, the work it takes on and what waits there.
/// There is nothing here that says yes for the person, and there must not be: a question of HQ's can
/// be answered, and a request can only be turned down.
#[async_trait]
pub trait Desk: Send + Sync {
    /// Saves lines of the talk. A line that is already saved is left as it is.
    async fn keep(&self, lines: Vec<Line>) -> Result<()>;
    /// Reads what HQ has about `words`. Changes nothing.
    async fn look(&self, words: &str) -> Result<String>;
    /// Gives HQ the work asked for in line `line`, in the person's own words as saved.
    async fn hand(&self, line: u64) -> Result<Job>;
    /// Stops work handed over earlier in this talk.
    async fn stop(&self, job: &str) -> Result<Stopped>;
    /// Gives the work `job` the correction said in line `line`, in the person's own words as
    /// saved. When that work is already over, the line is handed over as work of its own.
    async fn change(&self, job: &str, line: u64) -> Result<Job>;
    /// Waits for something to tell about handed work.
    async fn news(&self) -> Result<Vec<News>>;
    /// Waits until what waits for the person is not what it last was, and gives all of it.
    async fn waiting(&self) -> Result<Vec<Card>>;
    /// Answers the question `card` with what the person said in line `line`, in their own words as
    /// saved. HQ refuses it for anything that is not a question a spoken answer counts for.
    async fn answer(&self, card: &str, line: u64) -> Result<()>;
    /// Answers the question `card` with the option the person pressed.
    async fn pick(&self, card: &str, option: &str) -> Result<()>;
    /// Turns `card` down.
    async fn decline(&self, card: &str) -> Result<()>;
    /// Keeps the notes of the plan as they are now, for "build it" and for after the talk.
    async fn note(&self, plan: &Plan) -> Result<()>;
    /// The plan of an earlier talk that `words` ask to go on with, which this talk then goes on in.
    async fn earlier(&self, words: &str) -> Result<Option<Plan>>;
    /// Closes the record and leaves the card in the chat.
    async fn close(&self, summary: Summary) -> Result<()>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Who {
    Owner,
    Hq,
}

/// One line of the talk as it is saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    /// Counts up from 1 in one talk.
    pub n: u64,
    pub who: Who,
    pub text: String,
    /// Milliseconds since the talk began.
    pub at_ms: u64,
}

/// Work HQ has taken on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    /// The person's words, shortened.
    pub words: String,
}

/// What came of taking work back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stopped {
    Stopped,
    /// Stopped, and a request of it is still in HQ waiting for an answer.
    CardLeft,
    /// It had already ended.
    Over,
    /// Helpers are at work on it, which a talk cannot stop.
    Helpers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Came {
    Done,
    Failed,
    /// It waits for a yes that only a tap in HQ gives.
    NeedsTap,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct News {
    pub job: String,
    pub came: Came,
    pub words: String,
    /// What HQ wrote.
    #[serde(default)]
    pub text: String,
}

/// What the person does with their hands during a talk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "act", rename_all = "snake_case")]
pub enum Act {
    Type {
        text: String,
    },
    Quiet,
    Mute {
        on: bool,
    },
    OffRecord {
        on: bool,
    },
    Listening {
        how: Listening,
    },
    /// An option of a question that waits was pressed.
    Pick {
        card: String,
        option: String,
    },
    /// Decline was pressed on something that waits.
    Decline {
        card: String,
    },
    /// Plan together was pressed.
    Plan {
        on: bool,
    },
    End,
}

#[derive(Debug)]
pub enum Input {
    Voice(Event),
    Act(Act),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Listening,
    Thinking,
    Speaking,
}

/// What the talk bar shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "show", rename_all = "snake_case")]
pub enum Shown {
    Ready {
        microphone: String,
        speaker: String,
        earbuds: bool,
    },
    State {
        state: State,
    },
    /// Words being said now, which can still change.
    Partial {
        text: String,
    },
    Level {
        value: u8,
    },
    Line {
        n: u64,
        who: Who,
        text: String,
    },
    /// More of the line HQ is saying.
    Saying {
        text: String,
    },
    Looking {
        words: String,
    },
    Handed {
        job: Job,
    },
    News {
        job: String,
        came: Came,
    },
    /// The person had this work stopped.
    Dropped {
        job: String,
    },
    /// What waits in HQ for the person, and which of it HQ named last.
    Waiting {
        cards: Vec<Card>,
        #[serde(default)]
        named: Vec<String>,
    },
    Muted {
        on: bool,
    },
    OffRecord {
        on: bool,
    },
    /// Whether a plan is being thought through, and its notes.
    Plan {
        on: bool,
        plan: Plan,
    },
    Waited {
        waits: Waits,
    },
    /// The talk goes on, but something did not work.
    Note {
        note: Slip,
    },
    Closing,
    Ended {
        how: Ended,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Slip {
    /// The quick model gave no answer.
    NoAnswer,
    /// HQ could not be reached to look or to save.
    NoHq,
    /// Work could not be handed over.
    NotHanded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "how", content = "why", rename_all = "snake_case")]
pub enum Ended {
    /// The talk is in the chat.
    Saved,
    /// Nothing was said, or all of it was off the record.
    Nothing,
    /// It could not be saved in HQ.
    NotSaved,
    /// It could not hear or speak.
    Failed(Trouble),
}

#[derive(Debug, Clone)]
pub struct Setup {
    /// What HQ's own side told about the person and the day.
    pub known: String,
    pub timing: Timing,
    /// A microphone nobody speaks into is closed after this long.
    pub silent_for: Duration,
}

/// Looks the front voice may make for one answer.
const MOST_LOOKS: usize = 2;
/// Letters of earlier lines the front voice is reminded of.
const REMEMBERED: usize = 6_000;
/// Lines of it. A lent model takes no more than 64 messages at once.
const MOST_REMEMBERED: usize = 48;
/// Letters kept of one thing that was found, or of what HQ wrote.
const FOUND: usize = 3_000;
/// How long a first word of an answer may take before the person is told.
const ANSWER_WITHIN: Duration = Duration::from_secs(20);
const LOOK_WITHIN: Duration = Duration::from_secs(12);
const HAND_WITHIN: Duration = Duration::from_secs(20);
const SUMMARY_WITHIN: Duration = Duration::from_secs(20);
const SAVE_WITHIN: Duration = Duration::from_secs(20);
/// Between two tries to hear news when HQ cannot be reached.
const NEWS_AGAIN: Duration = Duration::from_secs(5);

const LET_ME_LOOK: &str = "Let me look.";
const ON_IT: &str = "I'm on it. I'll tell you when it's ready.";
const PASSING_ON: &str = "Okay, I'll pass that on.";
const NO_ANSWER: &str = "I didn't manage an answer. Say it again, or type it.";
const NEWS_GOOD: &str = "What you asked for is ready. It's in the chat.";
const NEWS_BAD: &str = "What you asked for didn't work. The chat says why.";
/// A first sentence longer than this is not one to listen to.
const NEWS_ALOUD: usize = 200;
const NOT_FOUND: &str = "I can't reach HQ to look that up right now.";
const NOT_HANDED: &str = "I couldn't pass that on. Please ask again in the chat.";
const OFF_RECORD: &str =
    "We're off the record, so I can't pass that on. Turn the record on and ask again.";
const NEEDS_TAP: &str = "One of the things you asked for needs your tap. It's in HQ.";
const NOT_BY_VOICE: &str = "A spoken yes doesn't count for that. It needs your tap in HQ.";
const GOODBYE: &str = "Talk soon.";
const OKAY: &str = "Okay.";
const NEVER_MIND: &str = "Okay, never mind that.";
const NOTHING_TO_STOP: &str = "I'm not on anything of yours that I can stop.";
const STOPPED: &str = "Stopped.";
const CARD_LEFT: &str = "Stopped. It still has a request waiting in HQ, so don't approve that one.";
const ALREADY_OVER: &str = "That one had already finished, so there was nothing to stop.";
const HELPERS: &str =
    "Helpers are working on that one and I can't stop them from here. Stop them in HQ.";
const NOT_STOPPED: &str = "I couldn't stop it. Use Stop in HQ.";
/// Words of a job said back, so the person knows which one was stopped.
const NAMED_BY: usize = 8;

/// What comes back from the tasks at work.
enum Back {
    Part {
        reply: u64,
        text: String,
    },
    Looking {
        reply: u64,
        words: String,
    },
    Found {
        words: String,
        what: String,
    },
    Hand {
        reply: u64,
    },
    Change {
        reply: u64,
    },
    Answer {
        reply: u64,
    },
    /// Nothing when there was nothing to stop.
    Stopped(Result<Option<(String, Stopped)>>),
    /// What they wanted back was an answer, which HQ already has.
    TooLate,
    /// An answer or a no to a card went to HQ, or did not.
    Settled {
        card: String,
        went: Result<()>,
    },
    Waiting(Vec<Card>),
    /// The plan to go on with, when there is one.
    Earlier(Option<Plan>),
    /// The notes brought up to date with what was said up to line `upto`, when it worked.
    Noted {
        upto: u64,
        plan: Option<Plan>,
    },
    Over {
        reply: u64,
        slip: Option<Slip>,
    },
    Handed {
        job: Result<Job>,
    },
    News(Vec<News>),
    NotKept,
}

/// What the clerk does, one thing after another, so a line is saved before it is handed over.
enum Errand {
    Keep(Vec<Line>),
    Hand(u64),
    /// Correct the work last handed over with what line `.0` says.
    Change(u64),
    /// Stop the work last handed over.
    Stop,
    /// Answer a question with what line `.1` says.
    Answer(String, u64),
    /// Answer a question with an option.
    Pick(String, String),
    Decline(String),
    /// Keep the notes of the plan.
    Note(Plan),
}

/// What is asked of HQ once the person has heard the answer to it.
#[derive(Debug, Clone)]
enum Do {
    Hand,
    Change,
    Stop,
    /// Their words are the answer to this question.
    Answer(String),
    Decline(String),
}

/// Something HQ brings up by itself.
#[derive(Debug, Clone)]
enum Tell {
    News(News),
    /// A line that is said as it stands.
    Line(String),
    /// Name these of what waits, those that still do.
    Cards(Vec<String>),
}

/// The answer being made or heard.
struct Answer {
    reply: u64,
    /// What it answers. Nothing when HQ brings something up by itself.
    asked: Option<String>,
    written: String,
    heard: bool,
    over: bool,
    /// What to ask of HQ once the answer is heard.
    then: Option<Do>,
    /// The person's line, once it is saved.
    line: Option<u64>,
    news: Option<Tell>,
    /// It names cards.
    names: Option<Names>,
    /// The person is speaking, so it is only shown.
    silent: bool,
    task: Option<JoinHandle<()>>,
}

impl Drop for Answer {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

struct Talk {
    setup: Setup,
    model: Arc<dyn FrontModel>,
    desk: Arc<dyn Desk>,
    voice: UnboundedSender<Command>,
    show: UnboundedSender<Shown>,
    back: UnboundedSender<Back>,
    errands: UnboundedSender<Errand>,
    began: Instant,
    /// What was said, as the front voice is reminded of it.
    history: Vec<Message>,
    /// What was saved, for the summary.
    kept: Vec<Line>,
    lines: u64,
    found: VecDeque<(String, String)>,
    jobs: Vec<Job>,
    news: VecDeque<Tell>,
    cards: Naming,
    /// Lines that read a card out. Somebody else may have put its words there, so what a talk came
    /// to is not made from them.
    read_out: Vec<u64>,
    planning: Planning,
    answer: Option<Answer>,
    own: u64,
    off_record: bool,
    /// Since when nobody has said anything.
    quiet_since: Instant,
    /// Since when the person has not.
    owner_quiet_since: Instant,
    leaving: bool,
}

/// Runs a talk until the person ends it or it cannot go on, and leaves its card in the chat.
pub async fn run(
    setup: Setup,
    model: Arc<dyn FrontModel>,
    desk: Arc<dyn Desk>,
    mut inputs: UnboundedReceiver<Input>,
    voice: UnboundedSender<Command>,
    show: UnboundedSender<Shown>,
) -> Ended {
    let (back, mut results) = unbounded_channel();
    let (errands, todo) = unbounded_channel();
    let clerk = tokio::spawn(clerk(desk.clone(), todo, back.clone()));
    let listener = tokio::spawn(listen(desk.clone(), back.clone()));
    let watcher = tokio::spawn(watch(desk.clone(), back.clone()));
    let now = Instant::now();
    let mut talk = Talk {
        setup,
        model,
        desk,
        voice,
        show,
        back,
        errands,
        began: now,
        history: Vec::new(),
        kept: Vec::new(),
        lines: 0,
        found: VecDeque::new(),
        jobs: Vec::new(),
        news: VecDeque::new(),
        cards: Naming::default(),
        read_out: Vec::new(),
        planning: Planning::default(),
        answer: None,
        own: OWN_REPLIES_FROM,
        off_record: false,
        quiet_since: now,
        owner_quiet_since: now,
        leaving: false,
    };
    let failed = loop {
        let settled = talk.quiet_since + Duration::from_millis(talk.setup.timing.settle_ms);
        let tell_news = talk.answer.is_none() && !talk.news.is_empty();
        let left_alone = talk.owner_quiet_since + talk.silent_for();
        let stop = tokio::select! {
            input = inputs.recv() => match input {
                Some(Input::Voice(Event::Failed { why, detail })) => {
                    tracing::warn!(?why, detail, "the talk cannot hear or speak");
                    break Some(why);
                }
                Some(Input::Voice(event)) => talk.hear(event),
                Some(Input::Act(act)) => talk.act(act),
                None => true,
            },
            Some(back) = results.recv() => {
                talk.take(back);
                false
            }
            () = sleep_until(settled), if tell_news => {
                talk.bring_up();
                false
            }
            () = sleep_until(left_alone) => true,
        };
        if stop {
            break None;
        }
    };
    listener.abort();
    watcher.abort();
    talk.end(clerk, failed).await
}

/// Saves and hands over, in order. A line that could not be saved is tried again with the next.
async fn clerk(
    desk: Arc<dyn Desk>,
    mut todo: UnboundedReceiver<Errand>,
    back: UnboundedSender<Back>,
) -> Vec<Line> {
    let mut unsaved: Vec<Line> = Vec::new();
    // The work a correction or "scratch that" is about.
    let mut last: Option<String> = None;
    // The last thing that went to HQ was an answer, which cannot be taken back.
    let mut answered = false;
    while let Some(errand) = todo.recv().await {
        let (mut hand, mut change, mut settle) = (None, false, None);
        let stop = matches!(errand, Errand::Stop);
        match errand {
            Errand::Keep(lines) => unsaved.extend(lines),
            Errand::Hand(line) => hand = Some(line),
            Errand::Change(line) => (hand, change) = (Some(line), true),
            Errand::Stop => {}
            // The next notes say all of it again, so these are not tried twice.
            Errand::Note(plan) => {
                if within(desk.note(&plan)).await.is_err() {
                    let _ = back.send(Back::NotKept);
                }
            }
            settling => settle = Some(settling),
        }
        if !unsaved.is_empty() {
            match timeout(SAVE_WITHIN, desk.keep(unsaved.clone())).await {
                Ok(Ok(())) => unsaved.clear(),
                _ => {
                    let _ = back.send(Back::NotKept);
                }
            }
        }
        if let Some(line) = hand {
            let under_way = last.clone().filter(|_| change);
            let asked = async {
                match under_way.as_deref() {
                    Some(job) => desk.change(job, line).await,
                    None => desk.hand(line).await,
                }
            };
            let job = if unsaved.is_empty() {
                within(asked).await
            } else {
                Err(anyhow::anyhow!("the words were not saved"))
            };
            answered = false;
            match &job {
                Ok(job) => last = Some(job.id.clone()),
                // What was to be handed over is not at work, so it is not what comes next.
                Err(_) if !change => last = None,
                Err(_) => {}
            }
            let _ = back.send(Back::Handed { job });
        }
        if let Some(settling) = settle {
            let (card, went) = match settling {
                Errand::Answer(card, _) if !unsaved.is_empty() => {
                    (card, Err(anyhow::anyhow!("the words were not saved")))
                }
                Errand::Answer(card, line) => {
                    let went = within(desk.answer(&card, line)).await;
                    (card, went)
                }
                Errand::Pick(card, option) => {
                    let went = within(desk.pick(&card, &option)).await;
                    (card, went)
                }
                Errand::Decline(card) => {
                    let went = within(desk.decline(&card)).await;
                    (card, went)
                }
                _ => continue,
            };
            if went.is_ok() {
                (last, answered) = (None, true);
            }
            let _ = back.send(Back::Settled { card, went });
        }
        if stop && answered {
            let _ = back.send(Back::TooLate);
        } else if stop {
            let stopped = match &last {
                Some(job) => within(desk.stop(job))
                    .await
                    .map(|how| Some((job.clone(), how))),
                None => Ok(None),
            };
            // Stopped work is not what a later correction or "scratch that" is about.
            if let Ok(Some((_, Stopped::Stopped | Stopped::CardLeft))) = &stopped {
                last = None;
            }
            let _ = back.send(Back::Stopped(stopped));
        }
    }
    unsaved
}

async fn within<T>(asked: impl Future<Output = Result<T>>) -> Result<T> {
    timeout(HAND_WITHIN, asked)
        .await
        .unwrap_or_else(|_| Err(anyhow::anyhow!("HQ took too long")))
}

async fn listen(desk: Arc<dyn Desk>, back: UnboundedSender<Back>) {
    loop {
        match desk.news().await {
            Ok(news) if news.is_empty() => {}
            Ok(news) => {
                if back.send(Back::News(news)).is_err() {
                    return;
                }
            }
            Err(e) => {
                tracing::debug!(error = %e, "no news of handed work");
                tokio::time::sleep(NEWS_AGAIN).await;
            }
        }
    }
}

/// Hears what waits for the person. An HQ that cannot tell is asked again only after a while.
async fn watch(desk: Arc<dyn Desk>, back: UnboundedSender<Back>) {
    loop {
        match desk.waiting().await {
            Ok(cards) => {
                if back.send(Back::Waiting(cards)).is_err() {
                    return;
                }
            }
            Err(e) => {
                tracing::debug!(error = %e, "what waits is not known");
                tokio::time::sleep(NEWS_AGAIN).await;
            }
        }
    }
}

impl Talk {
    fn shown(&self, shown: Shown) {
        let _ = self.show.send(shown);
    }

    fn state(&self, state: State) {
        self.shown(Shown::State { state });
    }

    /// Says a fixed line as part of reply `reply`.
    fn say(&mut self, reply: u64, text: &str) {
        let Some(answer) = self.answer.as_mut().filter(|a| a.reply == reply) else {
            return;
        };
        if !answer.written.is_empty() {
            answer.written.push(' ');
        }
        answer.written.push_str(text);
        if !answer.silent {
            let _ = self.voice.send(Command::Say {
                reply,
                text: text.to_string(),
            });
        }
        if answer.heard {
            self.shown(Shown::Saying { text: text.into() });
        }
    }

    fn save(&mut self, who: Who, text: &str) -> u64 {
        self.lines += 1;
        let line = Line {
            n: self.lines,
            who,
            text: text.to_string(),
            at_ms: self.began.elapsed().as_millis() as u64,
        };
        self.shown(Shown::Line {
            n: line.n,
            who,
            text: line.text.clone(),
        });
        if !self.off_record {
            self.kept.push(line.clone());
            let _ = self.errands.send(Errand::Keep(vec![line]));
        }
        self.lines
    }

    /// The talk as the front voice reads it, newest lines first in line for room.
    fn messages(&self) -> Vec<Message> {
        let working: Vec<String> = self.jobs.iter().map(|j| j.words.clone()).collect();
        let found: Vec<_> = self.found.iter().cloned().collect();
        let mut room = self.planning.remembers();
        let mut recent: Vec<Message> = self
            .history
            .iter()
            .rev()
            .take(MOST_REMEMBERED)
            .take_while(|m| {
                let fits = room >= m.content.len();
                room = room.saturating_sub(m.content.len());
                fits
            })
            .cloned()
            .collect();
        recent.push(front::told(
            &self.setup.known,
            &found,
            &working,
            self.cards.waiting(),
            self.cards.asked(),
            self.planning.on,
        ));
        recent.reverse();
        recent
    }

    fn hear(&mut self, event: Event) -> bool {
        match event {
            Event::Ready {
                microphone,
                speaker,
                earbuds,
            }
            | Event::Devices {
                microphone,
                speaker,
                earbuds,
            } => {
                self.shown(Shown::Ready {
                    microphone,
                    speaker,
                    earbuds,
                });
            }
            Event::Level { value } => self.shown(Shown::Level { value }),
            Event::Partial { text } => {
                self.touched();
                self.shown(Shown::Partial { text });
            }
            Event::Heard { turn, text } => {
                self.touched();
                return self.asked(turn, text);
            }
            Event::Resumed { turn } => {
                self.touched();
                if self.is_answering(turn) {
                    self.answer = None;
                }
                self.state(State::Listening);
            }
            Event::Sounding { reply, waits } => {
                self.sounding(reply);
                if let Some(waits) = waits {
                    self.shown(Shown::Waited { waits });
                }
            }
            Event::CutIn { reply, heard } => {
                self.touched();
                if self.is_answering(reply) {
                    self.answered(Some(&heard));
                }
                self.state(State::Listening);
            }
            Event::Spoken { reply } => {
                if self.is_answering(reply) {
                    self.answered(None);
                }
                self.quiet_since = Instant::now();
                self.state(State::Listening);
                return self.leaving;
            }
            Event::NotNow { reply } => {
                if self.is_answering(reply) {
                    self.not_now();
                }
                self.quiet_since = Instant::now();
            }
            Event::Failed { .. } => {}
        }
        false
    }

    /// The voice would not start: news waits, and an answer to typed words is only shown.
    fn not_now(&mut self) {
        let typed = self.answer.as_ref().is_some_and(|a| a.asked.is_some());
        if !typed {
            self.let_go();
            return;
        }
        let reply = self.answer.as_ref().map_or(0, |a| a.reply);
        self.sounding(reply);
        if let Some(answer) = &mut self.answer {
            answer.silent = true;
            if answer.over {
                self.answered(None);
            }
        }
    }

    /// Drops the answer under way. What was heard of it is kept, and news nobody heard waits again.
    fn let_go(&mut self) {
        if self.answer.as_ref().is_some_and(|a| a.heard) {
            self.answered(None);
        } else if let Some(mut answer) = self.answer.take()
            && let Some(news) = answer.news.take()
        {
            self.news.push_front(news);
        }
    }

    fn touched(&mut self) {
        self.quiet_since = Instant::now();
        self.owner_quiet_since = self.quiet_since;
    }

    fn is_answering(&self, reply: u64) -> bool {
        self.answer.as_ref().is_some_and(|a| a.reply == reply)
    }

    /// The person has said something. True when the talk is over at once.
    fn asked(&mut self, reply: u64, text: String) -> bool {
        // Said before any answer to the words before it was heard, so those are not yet acted on.
        let unheard = self
            .answer
            .as_ref()
            .is_some_and(|a| !a.heard && a.asked.is_some());
        self.let_go();
        let order = order(&text);
        if self.about_cards(reply, &text, order) {
            return false;
        }
        match order {
            Some(Order::Quiet) => {
                let _ = self.voice.send(Command::Hush);
                self.shown(Shown::Partial {
                    text: String::new(),
                });
                self.state(State::Listening);
                return false;
            }
            Some(Order::Approve) => {
                self.begin(reply, Some(text), None);
                self.say(reply, NOT_BY_VOICE);
                self.over(reply);
                return false;
            }
            Some(Order::Scratch) => {
                self.begin(reply, Some(text), None);
                if unheard {
                    self.say(reply, NEVER_MIND);
                } else {
                    if let Some(answer) = &mut self.answer {
                        answer.then = Some(Do::Stop);
                    }
                    self.say(reply, OKAY);
                }
                self.over(reply);
                return false;
            }
            Some(Order::Goodbye) => {
                self.begin(reply, None, None);
                self.say(reply, GOODBYE);
                self.over(reply);
                self.leaving = true;
                return false;
            }
            // With nothing named these are words like any other.
            Some(Order::Decline | Order::Later | Order::Waiting | Order::Again) | None => {}
        }
        let earlier = self.may_begin_plan(&text);
        let mut messages = self.messages();
        messages.extend(self.planning.reminder());
        messages.push(Message::new(Role::User, text.clone()));
        self.begin(reply, Some(text.clone()), None);
        self.write_or(
            reply,
            messages,
            MOST_LOOKS,
            NO_ANSWER.into(),
            earlier.then_some(text),
        );
        false
    }

    fn begin(&mut self, reply: u64, asked: Option<String>, news: Option<Tell>) {
        self.make_way();
        self.answer = Some(Answer {
            reply,
            asked,
            written: String::new(),
            heard: false,
            over: false,
            then: None,
            line: None,
            news,
            names: None,
            silent: false,
            task: None,
        });
        self.state(State::Thinking);
    }

    /// Has the front voice write reply `reply`. With `earlier` it first gets the plan those words ask
    /// to go on with.
    fn write_or(
        &mut self,
        reply: u64,
        messages: Vec<Message>,
        looks: usize,
        instead: String,
        earlier: Option<String>,
    ) {
        let task = tokio::spawn(write(
            self.model.clone(),
            self.desk.clone(),
            self.back.clone(),
            reply,
            messages,
            How {
                looks,
                first_part_chars: self.setup.timing.first_part_chars,
                instead,
                earlier,
            },
        ));
        if let Some(answer) = &mut self.answer {
            answer.task = Some(task);
        }
    }

    fn over(&mut self, reply: u64) {
        if let Some(answer) = self.answer.as_mut().filter(|a| a.reply == reply) {
            answer.over = true;
            if answer.silent {
                self.answered(None);
            } else {
                let _ = self.voice.send(Command::Said { reply });
            }
        }
    }

    /// HQ is heard, so what the person said was the end of it.
    fn sounding(&mut self, reply: u64) {
        let Some(answer) = self.answer.as_mut().filter(|a| a.reply == reply) else {
            return;
        };
        answer.heard = true;
        let (asked, then, written) = (
            answer.asked.clone(),
            answer.then.take(),
            answer.written.clone(),
        );
        let names = answer.names.clone();
        self.state(State::Speaking);
        let line = asked.map(|text| {
            self.history.push(Message::new(Role::User, text.clone()));
            self.save(Who::Owner, &text)
        });
        if let Some(answer) = &mut self.answer {
            answer.line = line;
        }
        self.shown(Shown::Saying { text: written });
        let about_cards = names.is_some();
        self.cards.heard(names, line.is_some());
        if about_cards {
            self.show_waiting();
        }
        if let Some(then) = then {
            self.ask_hq(reply, then);
        }
    }

    /// The answer was heard to its end, or up to `cut`.
    fn answered(&mut self, cut: Option<&str>) {
        let Some(mut answer) = self.answer.take() else {
            return;
        };
        if !answer.heard {
            // They stopped HQ before it spoke. What they said still counts.
            if let Some(asked) = answer.asked.take() {
                self.history.push(Message::new(Role::User, asked.clone()));
                self.save(Who::Owner, &asked);
            }
            return;
        }
        let said = cut.map_or_else(|| std::mem::take(&mut answer.written), str::to_string);
        // The goodbye itself is not part of the record.
        if has_words(&said) && !self.leaving {
            let mut content = said.clone();
            if cut.is_some() {
                content.push_str(" [They cut in here.]");
            }
            self.history.push(Message::new(Role::Assistant, content));
            let line = self.save(Who::Hq, &said);
            if answer.names.is_some() {
                self.read_out.push(line);
            }
        }
        self.write_notes();
    }

    /// Asks `then` of HQ, now or as soon as the answer is heard.
    fn ask_hq(&mut self, reply: u64, then: Do) {
        let Some(answer) = self.answer.as_mut().filter(|a| a.reply == reply) else {
            return;
        };
        if !answer.heard {
            answer.then = Some(then);
            return;
        }
        // Stopping and turning down send none of their words, so they also work off the record.
        let errand = match (then, answer.line.filter(|_| !self.off_record)) {
            (Do::Stop, _) => Errand::Stop,
            (Do::Decline(card), _) => Errand::Decline(card),
            (Do::Answer(card), Some(line)) => Errand::Answer(card, line),
            (Do::Hand, Some(line)) => Errand::Hand(line),
            (Do::Change, Some(line)) => Errand::Change(line),
            (Do::Hand | Do::Change | Do::Answer(_), None) => return,
        };
        let _ = self.errands.send(errand);
    }

    /// What the person is told about work they had stopped.
    fn stopped(&mut self, stopped: Result<Option<(String, Stopped)>>) {
        let line = match stopped {
            Ok(None) => NOTHING_TO_STOP.to_string(),
            Ok(Some((id, how))) => match how {
                Stopped::Over => ALREADY_OVER.to_string(),
                Stopped::Helpers => HELPERS.to_string(),
                Stopped::Stopped | Stopped::CardLeft => {
                    let named = self.jobs.iter().find(|j| j.id == id).map(|j| {
                        let words: Vec<&str> = j.words.split_whitespace().take(NAMED_BY).collect();
                        words
                            .join(" ")
                            .trim_end_matches(['.', ',', '?', '!'])
                            .to_string()
                    });
                    self.jobs.retain(|j| j.id != id);
                    self.news
                        .retain(|t| !matches!(t, Tell::News(n) if n.job == id));
                    self.shown(Shown::Dropped { job: id });
                    match (how, named) {
                        (Stopped::CardLeft, _) => CARD_LEFT.to_string(),
                        (_, Some(words)) => format!("Stopped: {words}."),
                        (_, None) => STOPPED.to_string(),
                    }
                }
            },
            Err(e) => {
                tracing::warn!(error = %e, "work was not stopped");
                NOT_STOPPED.to_string()
            }
        };
        self.news.push_back(Tell::Line(line));
    }

    fn take(&mut self, back: Back) {
        match back {
            Back::Part { reply, text } => self.say(reply, &text),
            Back::Looking { reply, words } if self.is_answering(reply) => {
                if self.answer.as_ref().is_some_and(|a| a.written.is_empty()) {
                    self.say(reply, LET_ME_LOOK);
                }
                self.shown(Shown::Looking { words });
            }
            Back::Looking { .. } => {}
            Back::Found { words, what } => {
                self.found.push_back((words, what));
                while self.found.len() > MOST_LOOKS {
                    self.found.pop_front();
                }
            }
            back @ (Back::Hand { reply } | Back::Change { reply } | Back::Answer { reply }) => {
                let then = match back {
                    Back::Change { .. } => Do::Change,
                    Back::Answer { .. } => self.answer_by_front(),
                    _ => Do::Hand,
                };
                if self.off_record && self.is_answering(reply) {
                    self.say(reply, OFF_RECORD);
                    if let Some(answer) = &mut self.answer
                        && let Some(task) = answer.task.take()
                    {
                        task.abort();
                    }
                    self.over(reply);
                } else {
                    self.ask_hq(reply, then);
                }
            }
            Back::Stopped(stopped) => self.stopped(stopped),
            Back::TooLate => self
                .news
                .push_back(Tell::Line(session_cards::TOO_LATE.to_string())),
            Back::Settled { card, went } => self.settled(card, went),
            Back::Waiting(cards) => self.waiting(cards),
            Back::Earlier(plan) => self.go_on_with(plan),
            Back::Noted { upto, plan } => self.noted(upto, plan),
            Back::Over { reply, slip } => {
                if let Some(note) = slip {
                    self.shown(Shown::Note { note });
                }
                self.over(reply);
            }
            Back::Handed { job: Ok(job) } => {
                // A correction taken by work already under way is not new work.
                if !self.jobs.iter().any(|j| j.id == job.id) {
                    self.shown(Shown::Handed { job: job.clone() });
                    self.jobs.push(job);
                }
            }
            Back::Handed { job: Err(e) } => {
                tracing::warn!(error = %e, "work was not handed over");
                self.shown(Shown::Note {
                    note: Slip::NotHanded,
                });
                self.news.push_back(Tell::Line(NOT_HANDED.to_string()));
            }
            Back::News(news) => {
                for item in news {
                    self.shown(Shown::News {
                        job: item.job.clone(),
                        came: item.came,
                    });
                    if item.came != Came::NeedsTap {
                        self.jobs.retain(|j| j.id != item.job);
                    }
                    // HQ names the request itself, which says more than that there is one.
                    if item.came == Came::NeedsTap && self.cards.all.is_some() {
                        continue;
                    }
                    self.news.push_back(Tell::News(item));
                }
            }
            Back::NotKept => self.shown(Shown::Note { note: Slip::NoHq }),
        }
    }

    /// Tells the next piece of news. The voice refuses it while the person is speaking, and then it
    /// waits here again.
    fn bring_up(&mut self) {
        let Some(news) = self.news.pop_front() else {
            return;
        };
        let named = match &news {
            Tell::Cards(ids) => match self.name(ids) {
                Some(named) => Some(named),
                // They were answered in the meantime.
                None => return,
            },
            _ => None,
        };
        self.own += 1;
        let reply = self.own;
        self.begin(reply, None, Some(news.clone()));
        if let Some((line, names)) = named {
            if let Some(answer) = &mut self.answer {
                answer.names = Some(names);
            }
            self.say(reply, &line);
            self.over(reply);
            return;
        }
        let fixed = match &news {
            Tell::Line(line) => Some(line.as_str()),
            Tell::News(news) if news.came == Came::NeedsTap => Some(NEEDS_TAP),
            Tell::News(_) | Tell::Cards(_) => None,
        };
        if let Some(text) = fixed {
            self.say(reply, text);
            self.over(reply);
            return;
        }
        let Tell::News(news) = news else { return };
        let result: String = news.text.chars().take(FOUND).collect();
        self.found.push_back((news.words.clone(), result.clone()));
        while self.found.len() > MOST_LOOKS {
            self.found.pop_front();
        }
        let mut messages = self.messages();
        messages.push(front::finished(
            &news.words,
            &result,
            news.came == Came::Done,
        ));
        let instead = in_place_of_news(&result, news.came == Came::Done);
        self.write_or(reply, messages, 0, instead, None);
    }

    fn act(&mut self, act: Act) -> bool {
        match act {
            Act::Type { text } if has_words(&text) => {
                self.touched();
                self.stop_speaking();
                self.own += 1;
                return self.asked(self.own, text);
            }
            Act::Type { .. } => {}
            Act::Quiet => {
                self.touched();
                self.stop_speaking();
                self.state(State::Listening);
            }
            Act::Mute { on } => {
                self.touched();
                let _ = self.voice.send(Command::Mute { on });
                self.shown(Shown::Muted { on });
            }
            Act::OffRecord { on } => {
                self.off_record = on;
                self.shown(Shown::OffRecord { on });
            }
            Act::Listening { how } => {
                let _ = self.voice.send(Command::Listening { how });
            }
            Act::Pick { card, option } => {
                self.pressed(&card.clone(), Errand::Pick(card, option));
            }
            Act::Plan { on } => self.plan_pressed(on),
            Act::Decline { card } => self.pressed(&card.clone(), Errand::Decline(card)),
            Act::End => return true,
        }
        false
    }

    /// Stops HQ at once. What it had begun to say counts as said.
    fn stop_speaking(&mut self) {
        let _ = self.voice.send(Command::Hush);
        self.answered(None);
    }

    async fn end(mut self, clerk: JoinHandle<Vec<Line>>, failed: Option<Trouble>) -> Ended {
        // The microphone closes first. Nothing said from here on is heard.
        let _ = self.voice.send(Command::End);
        self.shown(Shown::Closing);
        if let Some(answer) = &self.answer
            && answer.heard
        {
            self.answered(None);
        }
        self.answer = None;
        let read_out = std::mem::take(&mut self.read_out);
        let planning = std::mem::take(&mut self.planning);
        let (kept, desk, model) = (
            std::mem::take(&mut self.kept),
            self.desk.clone(),
            self.model.clone(),
        );
        let show = self.show.clone();
        // Lets the clerk finish what it has and stop.
        drop(self);
        let mut how = if kept.is_empty() {
            clerk.abort();
            Ended::Nothing
        } else {
            let (unsaved, summary) = tokio::join!(clerk, planning.sum_up(model, &kept, &read_out));
            let (summary, plan) = summary;
            let unsaved = unsaved.unwrap_or_else(|_| kept.clone());
            let close = async {
                if !unsaved.is_empty() {
                    desk.keep(unsaved).await?;
                }
                if let Some(plan) = plan
                    && let Err(e) = desk.note(&plan).await
                {
                    tracing::warn!(error = %e, "the last notes of the plan were not kept");
                }
                desk.close(summary).await
            };
            match timeout(SAVE_WITHIN, close).await {
                Ok(Ok(())) => Ended::Saved,
                Ok(Err(e)) => {
                    tracing::warn!(error = %e, "the talk was not saved");
                    Ended::NotSaved
                }
                Err(_) => Ended::NotSaved,
            }
        };
        if let Some(why) = failed {
            how = Ended::Failed(why);
        }
        let _ = show.send(Shown::Ended { how });
        how
    }
}

/// What one answer may do.
struct How {
    /// How often it may look something up.
    looks: usize,
    first_part_chars: usize,
    /// Said when the model writes nothing that can be.
    instead: String,
    /// Words that ask to go on with an earlier plan.
    earlier: Option<String>,
}

/// What is said about work that is over when the front voice finds no words for it. HQ is asked to
/// begin its answer with the one thing to say aloud, so that is it.
fn in_place_of_news(result: &str, well: bool) -> String {
    if !well {
        return NEWS_BAD.to_string();
    }
    let line = result.lines().find(|l| has_words(l)).unwrap_or_default();
    let end = ready(line, false, 0).unwrap_or(line.len());
    match line[..end].trim() {
        first if has_words(first) && first.chars().count() <= NEWS_ALOUD => first.to_string(),
        _ => NEWS_GOOD.to_string(),
    }
}

/// Writes one answer: says its parts as they come, looks things up in between, and tells when the
/// work is to be handed over.
async fn write(
    model: Arc<dyn FrontModel>,
    desk: Arc<dyn Desk>,
    back: UnboundedSender<Back>,
    reply: u64,
    mut messages: Vec<Message>,
    how: How,
) {
    let How {
        looks,
        first_part_chars,
        instead,
        earlier,
    } = how;
    let tell = |b: Back| {
        let _ = back.send(b);
    };
    let part = |text: &str| Back::Part {
        reply,
        text: text.to_string(),
    };
    if let Some(words) = earlier {
        let plan = timeout(LOOK_WITHIN, desk.earlier(&words)).await;
        let plan = plan.ok().and_then(Result::ok).flatten();
        let at = messages.len().saturating_sub(1);
        messages.insert(at, plan::taken_up(plan.as_ref()));
        tell(Back::Earlier(plan));
    }
    let (mut said, mut handed, mut slip) = (false, false, None);
    let (mut changed, mut answered) = (false, false);
    for round in 0..=looks {
        // Only the very first part may stop at a comma.
        let mut reader = Reader::new(if said { usize::MAX } else { first_part_chars });
        let mut look = None;
        let asked = timeout(ANSWER_WITHIN, model.write(messages.clone())).await;
        let Ok(Ok(mut stream)) = asked else {
            slip = Some(Slip::NoAnswer);
            break;
        };
        loop {
            let (pieces, over) = match timeout(ANSWER_WITHIN, stream.next()).await {
                Ok(Some(Ok(more))) => (reader.push(&more), false),
                Ok(None) => (reader.finish(), true),
                Ok(Some(Err(_))) | Err(_) => {
                    slip = Some(Slip::NoAnswer);
                    (reader.finish(), true)
                }
            };
            for piece in pieces {
                match piece {
                    Piece::Say(text) => {
                        said = true;
                        tell(part(&text));
                    }
                    Piece::Hand if !handed => {
                        handed = true;
                        tell(Back::Hand { reply });
                    }
                    Piece::Change if !handed => {
                        (handed, changed) = (true, true);
                        tell(Back::Change { reply });
                    }
                    Piece::Answer if !handed => {
                        (handed, changed, answered) = (true, true, true);
                        tell(Back::Answer { reply });
                    }
                    Piece::Hand | Piece::Change | Piece::Answer => {}
                    Piece::Look(words) => look = Some(words),
                }
            }
            if over || answered || look.is_some() {
                break;
            }
        }
        // A look is no use once there is no round left to answer in.
        let Some(words) = look.filter(|_| round < looks) else {
            break;
        };
        tell(Back::Looking {
            reply,
            words: words.clone(),
        });
        match timeout(LOOK_WITHIN, desk.look(&words)).await {
            Ok(Ok(what)) => {
                let what: String = what.chars().take(FOUND).collect();
                messages.push(Message::new(Role::Assistant, format!("LOOK: {words}")));
                messages.push(front::found(&words, &what));
                tell(Back::Found { words, what });
            }
            _ => {
                tell(part(NOT_FOUND));
                tell(Back::Over {
                    reply,
                    slip: Some(Slip::NoHq),
                });
                return;
            }
        }
        said = false;
    }
    if handed && !said {
        tell(part(if changed { PASSING_ON } else { ON_IT }));
    } else if !said {
        slip = Some(Slip::NoAnswer);
        tell(part(&instead));
    }
    tell(Back::Over { reply, slip });
}

#[path = "session_cards.rs"]
mod session_cards;
use session_cards::{Names, Naming};

#[path = "session_plan.rs"]
mod session_plan;
use session_plan::Planning;

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
