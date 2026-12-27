//! What is waiting to be heard. The speaker takes sound from here as it needs it.

use std::collections::VecDeque;
use std::time::Instant;

enum Item {
    Part {
        reply: u64,
        text: String,
        sound: Vec<f32>,
        played: usize,
    },
    /// Reply `0` has no more parts.
    End(u64),
}

/// What the person has just heard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Note {
    First { reply: u64, at: Instant },
    Done { reply: u64 },
}

#[derive(Default)]
pub struct Playing {
    items: VecDeque<Item>,
    /// The reply being heard, and the parts of it that have begun.
    now: Option<(u64, Vec<String>)>,
    held: bool,
}

impl Playing {
    pub fn add(&mut self, reply: u64, text: String, sound: Vec<f32>) {
        self.items.push_back(Item::Part {
            reply,
            text,
            sound,
            played: 0,
        });
    }

    pub fn end(&mut self, reply: u64) {
        self.items.push_back(Item::End(reply));
    }

    /// Stops at the next sample until released. What is waiting stays.
    pub fn hold(&mut self, on: bool) {
        self.held = on;
    }

    /// Drops everything and gives what was heard of the reply under way.
    pub fn clear(&mut self) -> String {
        self.items.clear();
        self.held = false;
        self.now
            .take()
            .map(|(_, parts)| parts.join(" "))
            .unwrap_or_default()
    }

    /// Fills `out`, whose first sample leaves the speaker at `leaves`, at `rate` samples a second.
    pub fn fill(
        &mut self,
        out: &mut [f32],
        leaves: Instant,
        rate: u32,
        mut note: impl FnMut(Note),
    ) {
        out.fill(0.0);
        if self.held {
            return;
        }
        let mut filled = 0;
        while let Some(item) = self.items.front_mut() {
            match item {
                Item::End(reply) => {
                    let reply = *reply;
                    self.items.pop_front();
                    self.now = None;
                    note(Note::Done { reply });
                }
                Item::Part { sound, played, .. } if *played >= sound.len() && *played > 0 => {
                    self.items.pop_front();
                }
                Item::Part {
                    reply,
                    text,
                    sound,
                    played,
                } => {
                    if filled == out.len() {
                        return;
                    }
                    if *played == 0 {
                        let text = std::mem::take(text);
                        match &mut self.now {
                            Some((now, parts)) if *now == *reply => parts.push(text),
                            _ => {
                                self.now = Some((*reply, vec![text]));
                                let ahead = filled as f64 / f64::from(rate);
                                note(Note::First {
                                    reply: *reply,
                                    at: leaves + std::time::Duration::from_secs_f64(ahead),
                                });
                            }
                        }
                        if sound.is_empty() {
                            self.items.pop_front();
                            continue;
                        }
                    }
                    let n = (sound.len() - *played).min(out.len() - filled);
                    out[filled..filled + n].copy_from_slice(&sound[*played..*played + n]);
                    *played += n;
                    filled += n;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(p: &mut Playing, samples: usize) -> (Vec<f32>, Vec<Note>) {
        let mut out = vec![9.0; samples];
        let mut notes = Vec::new();
        p.fill(&mut out, Instant::now(), 1000, |n| notes.push(n));
        (out, notes)
    }

    #[test]
    fn parts_follow_each_other_and_the_first_and_the_end_are_told_once() {
        let mut p = Playing::default();
        p.add(1, "One.".into(), vec![0.1; 3]);
        p.add(1, "Two.".into(), vec![0.2; 3]);
        p.end(1);
        let (out, notes) = play(&mut p, 4);
        assert_eq!(out, [0.1, 0.1, 0.1, 0.2]);
        assert!(matches!(notes[..], [Note::First { reply: 1, .. }]));
        let (out, notes) = play(&mut p, 4);
        assert_eq!(out, [0.2, 0.2, 0.0, 0.0]);
        assert_eq!(notes, [Note::Done { reply: 1 }]);
    }

    #[test]
    fn cutting_in_tells_what_was_heard_and_not_the_rest() {
        let mut p = Playing::default();
        p.add(4, "One.".into(), vec![0.1; 3]);
        p.add(4, "Two.".into(), vec![0.2; 3]);
        play(&mut p, 2);
        assert_eq!(p.clear(), "One.");
        assert_eq!(play(&mut p, 2).0, [0.0, 0.0]);
        assert_eq!(p.clear(), "");
    }

    #[test]
    fn held_sound_waits_where_it_was() {
        let mut p = Playing::default();
        p.add(1, "One.".into(), vec![0.1, 0.2, 0.3]);
        play(&mut p, 1);
        p.hold(true);
        assert_eq!(play(&mut p, 2).0, [0.0, 0.0]);
        p.hold(false);
        assert_eq!(play(&mut p, 2).0, [0.2, 0.3]);
    }

    #[test]
    fn a_reply_with_nothing_to_say_still_ends() {
        let mut p = Playing::default();
        p.end(7);
        assert_eq!(play(&mut p, 1).1, [Note::Done { reply: 7 }]);
    }
}
