//! A timeline or roadmap: what happened, what is under way and what comes next, down the page or
//! across it.

use super::{Drawing, Fluid, block, mark};
use crate::Finding;
use crate::layout::text::{Wrapped, widest_word, wrap};
use crate::model::{Element, Kind};
use crate::paint::{Align, Rect, Shape, Style};
use crate::theme::{Rgba, Theme};

const TITLE: (f32, u16) = (16.0, 600);
const NAME: (f32, u16) = (14.0, 600);
const DETAIL: (f32, u16) = (13.0, 400);
const WHEN: (f32, u16) = (13.0, 500);
/// From the dates to the line, and from the line to the words.
const RAIL: f32 = 34.0;
/// The narrowest a step across the page can be.
const SLOT: f32 = 96.0;
const MAX_EVENTS: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    Done,
    Now,
    Next,
    Plain,
}

struct Event {
    id: String,
    when: String,
    name: String,
    detail: String,
    state: State,
    color: Rgba,
}

struct Timeline {
    id: String,
    title: String,
    across: bool,
    events: Vec<Event>,
    theme: Theme,
}

struct Set {
    when: Wrapped,
    name: Wrapped,
    detail: Wrapped,
}

impl Set {
    fn words_height(&self) -> f32 {
        let detail = if self.detail.lines.is_empty() {
            0.0
        } else {
            self.detail.height()
        };
        self.name.height() + detail
    }
}

/// Words that may be absent, which take no room then.
fn set(text: &str, (size, weight): (f32, u16), max: f32) -> Wrapped {
    let mut out = wrap(text, size, weight, max, None);
    if text.is_empty() {
        out.lines.clear();
    }
    out
}

impl Timeline {
    fn title_height(&self, width: f32) -> f32 {
        if self.title.is_empty() {
            0.0
        } else {
            wrap(&self.title, TITLE.0, TITLE.1, width, Some(3)).height() + 10.0
        }
    }

    fn date_width(&self) -> f32 {
        self.events
            .iter()
            .map(|e| crate::fonts::width(&e.when, WHEN.0, WHEN.1))
            .fold(0.0, f32::max)
            .min(100.0)
            .ceil()
    }

    fn sets(&self, width: f32) -> Vec<Set> {
        let (dates, room) = if self.across {
            let slot = width / self.events.len().max(1) as f32 - 12.0;
            (slot, slot)
        } else {
            let dates = self.date_width();
            (dates + 1.0, width - dates - RAIL - 10.0)
        };
        self.events
            .iter()
            .map(|e| Set {
                when: set(&e.when, WHEN, dates.max(24.0)),
                name: set(&e.name, NAME, room.max(40.0)),
                detail: set(&e.detail, DETAIL, room.max(40.0)),
            })
            .collect()
    }

    fn dot(&self, drawing: &mut Drawing, event: &Event, x: f32, y: f32) {
        let r = if event.state == State::Now { 8.0 } else { 6.0 };
        let circle = |r: f32| Rect {
            x: x - r,
            y: y - r,
            w: r * 2.0,
            h: r * 2.0,
        };
        let style = match event.state {
            State::Done | State::Plain => Style {
                fill: Some(event.color),
                ..Default::default()
            },
            State::Now => Style {
                fill: Some(self.theme.bg),
                stroke: Some((event.color, 4.0)),
                ..Default::default()
            },
            State::Next => Style {
                fill: Some(self.theme.bg),
                stroke: Some((self.theme.muted, 2.0)),
                ..Default::default()
            },
        };
        drawing.scene.shapes.push(Shape::Ellipse(circle(r), style));
        if event.state == State::Done {
            drawing.scene.shapes.push(Shape::Path(
                format!("M {:.1} {:.1} l 2.2 2.2 l 4 -4.4", x - 3.0, y + 0.2),
                Style {
                    stroke: Some((self.theme.bg, 1.6)),
                    ..Default::default()
                },
            ));
        }
    }

    /// The stretch of line leading to `next`: dashed while it has not happened yet.
    fn rail(&self, drawing: &mut Drawing, next: State, path: String) {
        let ahead = next == State::Next;
        drawing.scene.shapes.push(Shape::Path(
            path,
            Style {
                stroke: Some((
                    if ahead {
                        self.theme.muted
                    } else {
                        self.theme.accent
                    },
                    2.0,
                )),
                dashed: ahead,
                ..Default::default()
            },
        ));
    }

    fn card(&self, drawing: &mut Drawing, event: &Event, r: Rect) {
        if event.state == State::Now {
            drawing.scene.shapes.push(Shape::Rect(
                r,
                Style {
                    fill: Some(self.theme.tinted(event.color, 0.10).0),
                    radius: 10.0,
                    ..Default::default()
                },
            ));
        }
    }

    fn down(&self, drawing: &mut Drawing, top: f32, width: f32) {
        let dates = self.date_width();
        let x = dates + RAIL / 2.0;
        let left = dates + RAIL;
        let mut y = top;
        let mut last: Option<f32> = None;
        for (event, s) in self.events.iter().zip(self.sets(width)) {
            let tall = s.words_height().max(s.when.height()) + 12.0;
            let mid = y + 6.0 + s.name.line_height / 2.0;
            if let Some(from) = last {
                self.rail(
                    drawing,
                    event.state,
                    format!("M {x:.1} {:.1} V {:.1}", from + 11.0, mid - 11.0),
                );
            }
            last = Some(mid);
            let card = Rect {
                x: left - 8.0,
                y,
                w: width - left + 8.0,
                h: tall,
            };
            self.card(drawing, event, card);
            block(
                &mut drawing.scene,
                &s.when,
                (dates, mid - s.when.line_height / 2.0),
                WHEN,
                self.theme.muted,
                Align::End,
            );
            self.dot(drawing, event, x, mid);
            let ink = if event.state == State::Next {
                self.theme.muted
            } else {
                self.theme.text
            };
            block(
                &mut drawing.scene,
                &s.name,
                (left, y + 6.0),
                NAME,
                ink,
                Align::Start,
            );
            block(
                &mut drawing.scene,
                &s.detail,
                (left, y + 6.0 + s.name.height()),
                DETAIL,
                self.theme.muted,
                Align::Start,
            );
            let whole = Rect {
                x: 0.0,
                y,
                w: width,
                h: tall,
            };
            mark(
                &mut drawing.scene,
                &event.id,
                "event",
                1,
                whole,
                &event.name,
            );
            y += tall + 10.0;
        }
    }

    fn date_row(&self, sets: &[Set]) -> f32 {
        sets.iter().map(|s| s.when.height()).fold(0.0, f32::max)
    }

    fn sideways(&self, drawing: &mut Drawing, top: f32, width: f32, findings: &mut Vec<Finding>) {
        let slot = width / self.events.len().max(1) as f32;
        let squeezed = slot < SLOT
            || self
                .events
                .iter()
                .any(|e| widest_word(&e.name, NAME.0, NAME.1) > slot - 12.0);
        if squeezed {
            findings.push(Finding::new(
                &self.id,
                "has too many events to read across this width; leave `direction` out",
            ));
        }
        let sets = self.sets(width);
        let dates = self.date_row(&sets);
        let rail = top + dates + 14.0;
        for (i, (event, s)) in self.events.iter().zip(&sets).enumerate() {
            let cx = slot * (i as f32 + 0.5);
            if i > 0 {
                self.rail(
                    drawing,
                    event.state,
                    format!("M {:.1} {rail:.1} H {:.1}", cx - slot + 11.0, cx - 11.0),
                );
            }
            let words = Rect {
                x: cx - slot / 2.0 + 2.0,
                y: rail + 14.0,
                w: slot - 4.0,
                h: s.words_height() + 8.0,
            };
            self.card(drawing, event, words);
            block(
                &mut drawing.scene,
                &s.when,
                (cx, top),
                WHEN,
                self.theme.muted,
                Align::Center,
            );
            self.dot(drawing, event, cx, rail);
            let ink = if event.state == State::Next {
                self.theme.muted
            } else {
                self.theme.text
            };
            block(
                &mut drawing.scene,
                &s.name,
                (cx, words.y + 4.0),
                NAME,
                ink,
                Align::Center,
            );
            block(
                &mut drawing.scene,
                &s.detail,
                (cx, words.y + 4.0 + s.name.height()),
                DETAIL,
                self.theme.muted,
                Align::Center,
            );
            let whole = Rect {
                x: cx - slot / 2.0,
                y: top,
                w: slot,
                h: words.bottom() - top,
            };
            mark(
                &mut drawing.scene,
                &event.id,
                "event",
                1,
                whole,
                &event.name,
            );
        }
    }
}

impl Fluid for Timeline {
    fn natural_width(&self) -> f32 {
        if self.across {
            (self.events.len() as f32 * 160.0).clamp(320.0, 1600.0)
        } else {
            400.0
        }
    }

    fn min_width(&self) -> f32 {
        240.0
    }

    fn height(&self, width: f32) -> f32 {
        let sets = self.sets(width);
        let body = if self.across {
            let words = sets.iter().map(Set::words_height).fold(0.0, f32::max);
            self.date_row(&sets) + 14.0 + 14.0 + words + 8.0
        } else {
            let rows: f32 = sets
                .iter()
                .map(|s| s.words_height().max(s.when.height()) + 22.0)
                .sum();
            (rows - 10.0).max(24.0)
        };
        self.title_height(width) + body
    }

    fn draw(&self, width: f32, height: f32, findings: &mut Vec<Finding>) -> Drawing {
        let mut drawing = Drawing {
            w: width,
            h: height,
            ..Default::default()
        };
        if !self.title.is_empty() {
            let title = wrap(&self.title, TITLE.0, TITLE.1, width, Some(3));
            block(
                &mut drawing.scene,
                &title,
                (0.0, 0.0),
                TITLE,
                self.theme.text,
                Align::Start,
            );
        }
        let top = self.title_height(width);
        if self.across {
            self.sideways(&mut drawing, top, width, findings);
        } else {
            self.down(&mut drawing, top, width);
        }
        drawing
    }
}

pub(crate) fn timeline(el: &Element, theme: &Theme, findings: &mut Vec<Finding>) -> Box<dyn Fluid> {
    let mut events: Vec<Event> = el
        .children
        .iter()
        .filter(|c| c.kind == Kind::Event)
        .map(|c| {
            let state = match c.attr("state") {
                None => State::Plain,
                Some("done") => State::Done,
                Some("now") => State::Now,
                Some("next") => State::Next,
                Some(other) => {
                    findings.push(Finding::new(
                        &c.id,
                        format!("`{other}` is not a state; use done, now or next"),
                    ));
                    State::Plain
                }
            };
            // `<event title="X">detail</event>`, or just `<event>X</event>`.
            let (name, detail) = match c.attr("title") {
                Some(t) => (t.to_string(), c.text.clone()),
                None => (c.text.clone(), String::new()),
            };
            if name.is_empty() {
                findings.push(Finding::new(&c.id, "has no `title` or words"));
            }
            Event {
                id: c.id.clone(),
                when: c.attr("when").unwrap_or_default().to_string(),
                name,
                detail,
                state,
                color: c
                    .attr("tone")
                    .and_then(|t| theme.color(t))
                    .unwrap_or(theme.accent),
            }
        })
        .collect();
    if events.is_empty() {
        findings.push(Finding::new(&el.id, "needs <event> elements"));
    }
    if events.len() > MAX_EVENTS {
        findings.push(Finding::new(
            &el.id,
            format!("only the first {MAX_EVENTS} events are drawn"),
        ));
        events.truncate(MAX_EVENTS);
    }
    Box::new(Timeline {
        id: el.id.clone(),
        title: el.attr("title").unwrap_or_default().to_string(),
        across: el.attr("direction") == Some("right"),
        events,
        theme: theme.clone(),
    })
}
