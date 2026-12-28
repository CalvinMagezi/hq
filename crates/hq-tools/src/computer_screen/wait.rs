//! Waiting between steps: for something to show up or go, for the screen to stop changing, or for
//! a few seconds. It lets one call carry a whole flow (click Sign in, wait for Dashboard, carry on)
//! instead of looking again after every step. HQ does the waiting by reading and looking, so a
//! computer's host needs nothing new, and Stop ends a wait between two looks.

use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use hq_screen::plain_name;
use image::RgbImage;
use serde_json::Value;

/// How long a wait for a name or a still screen runs when `seconds` is left out.
const DEFAULT: u64 = 15;
/// The longest one wait, and all the waits of one call together.
const MOST: u64 = 60;
pub(super) const MOST_TOTAL: u64 = 90;
/// Between two readings of the screen.
pub(super) const EVERY: Duration = Duration::from_millis(1000);
/// A screen that cannot be read this many times running is not going to be: one app switching to
/// another, or a browser busy loading a page, fails a read or two and then answers.
const MOST_UNREAD: usize = 5;
/// Under this share of pixels changed, two pictures show the same screen: a blinking cursor moves
/// less than this, a spinner or a loading bar more.
const SAME: f64 = 0.0002;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Until {
    /// Something on the screen says this (or no longer does).
    Words {
        name: String,
        role: Option<String>,
        gone: bool,
    },
    /// Two looks in a row show the same screen.
    Still,
    /// Nothing but time.
    Time,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Wait {
    pub until: Until,
    /// The longest it runs; for [`Until::Time`], exactly how long.
    pub limit: Duration,
}

/// What a wait reads the screen through.
pub(super) trait Probe {
    /// `screen.ui`: what is on the screen by name.
    fn names(&mut self) -> Result<Value>;
    /// A small picture of the screen.
    fn picture(&mut self) -> Result<RgbImage>;
    /// Why the wait must end now (the owner stopped HQ), if it must.
    fn stopped(&mut self) -> Option<String>;
    fn pause(&mut self, time: Duration);
}

/// The wait a step asks for, `None` when it is not a wait, or why it cannot be one.
pub(super) fn parse(step: &Value) -> Option<std::result::Result<Wait, String>> {
    if step["type"] != "wait" {
        return None;
    }
    Some(read(step))
}

fn read(step: &Value) -> std::result::Result<Wait, String> {
    let text = |key: &str| {
        step.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|t| !t.is_empty())
    };
    let seconds = match step.get("seconds") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_u64()
                .filter(|n| (1..=MOST).contains(n))
                .ok_or_else(|| format!("wait: seconds is a whole number from 1 to {MOST}"))?,
        ),
    };
    let still = step["still"] == true;
    let until = match (text("name"), still) {
        (Some(_), true) => return Err("wait takes `name` or `still`, not both".into()),
        (Some(name), false) => Until::Words {
            name: name.to_string(),
            role: text("role").map(str::to_string),
            gone: step["gone"] == true,
        },
        (None, true) => Until::Still,
        (None, false) if seconds.is_some() => Until::Time,
        (None, false) => return Err("wait needs `name`, `still: true` or `seconds`".into()),
    };
    Ok(Wait {
        until,
        limit: Duration::from_secs(seconds.unwrap_or(DEFAULT)),
    })
}

/// A wait in words, for the card and the watch view.
pub(super) fn words(wait: &Wait) -> String {
    match &wait.until {
        Until::Words {
            name, gone: false, ..
        } => format!("wait for {name:?}"),
        Until::Words {
            name, gone: true, ..
        } => format!("wait for {name:?} to go"),
        Until::Still => "wait for the screen to settle".to_string(),
        Until::Time => format!("wait {} s", wait.limit.as_secs()),
    }
}

/// Whether any row of a `screen.ui` list says `wanted`, in its name or in what it holds.
fn shows(list: &Value, wanted: &str, role: Option<&str>) -> bool {
    let wanted = plain_name(wanted);
    list["elements"].as_array().is_some_and(|rows| {
        rows.iter()
            .filter(|row| role.is_none_or(|r| row["role"] == r))
            .any(|row| {
                ["name", "value"].iter().any(|k| {
                    row[*k]
                        .as_str()
                        .is_some_and(|t| plain_name(t).contains(&wanted))
                })
            })
    })
}

fn same(a: &RgbImage, b: &RgbImage) -> bool {
    if a.dimensions() != b.dimensions() {
        return false;
    }
    let changed = a
        .pixels()
        .zip(b.pixels())
        .filter(|(p, q)| p.0.iter().zip(q.0).any(|(x, y)| x.abs_diff(y) > 32))
        .count();
    (changed as f64) <= f64::from(a.width()) * f64::from(a.height()) * SAME
}

/// Runs the wait. `Ok(Some(why))` when what was waited for did not happen, so the steps after it
/// must not run.
pub(super) fn until(wait: &Wait, probe: &mut dyn Probe) -> Result<Option<String>> {
    let start = Instant::now();
    let mut spent = Duration::ZERO;
    let mut last: Option<RgbImage> = None;
    let mut matched = 0;
    let mut unread = 0;
    let mut answered = false;
    loop {
        if let Some(why) = probe.stopped() {
            return Ok(Some(why));
        }
        match &wait.until {
            Until::Time => {
                if spent >= wait.limit {
                    return Ok(None);
                }
            }
            Until::Words { name, role, gone } => {
                let seen = match probe.names() {
                    Ok(list) => {
                        unread = 0;
                        answered = true;
                        Some(shows(&list, name, role.as_deref()))
                    }
                    Err(why) => {
                        unread += 1;
                        // A screen that never answered before the time is up is reported as
                        // such; one that did is reported for what it did not show.
                        if unread >= MOST_UNREAD || !answered && spent + EVERY >= wait.limit {
                            return Err(why)
                                .context("cannot wait for words there, use `still: true`");
                        }
                        None
                    }
                };
                // A read that failed says nothing either way. Gone is only believed twice
                // running: a page's list can come back short once.
                matched = if seen.is_some_and(|there| there != *gone) {
                    matched + 1
                } else {
                    0
                };
                if matched >= if *gone { 2 } else { 1 } {
                    return Ok(None);
                }
            }
            Until::Still => {
                let now = probe.picture()?;
                matched = if last.as_ref().is_some_and(|l| same(l, &now)) {
                    matched + 1
                } else {
                    0
                };
                last = Some(now);
                if matched >= 2 {
                    return Ok(None);
                }
            }
        }
        // Time a slow reading took counts too.
        if wait.until != Until::Time {
            spent = spent.max(start.elapsed());
        }
        if spent >= wait.limit && wait.until != Until::Time {
            let seconds = wait.limit.as_secs();
            return Ok(Some(match &wait.until {
                Until::Words { name, gone, .. } => format!(
                    "{name:?} {} after {seconds} s",
                    if *gone {
                        "was still there"
                    } else {
                        "had not appeared"
                    }
                ),
                _ => format!("the screen was still changing after {seconds} s"),
            }));
        }
        let pause = EVERY.min(
            wait.limit
                .saturating_sub(spent)
                .max(Duration::from_millis(50)),
        );
        probe.pause(pause);
        spent += pause;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[derive(Default)]
    struct Fake {
        lists: Vec<Value>,
        pictures: Vec<u8>,
        stop_after: Option<usize>,
        /// Reads, from the first, that fail.
        unread: usize,
        asked: usize,
        paused: Duration,
    }

    impl Fake {
        fn next<T: Clone>(list: &[T], at: usize) -> T {
            list[at.min(list.len() - 1)].clone()
        }
    }

    impl Probe for Fake {
        fn names(&mut self) -> Result<Value> {
            let list = Self::next(&self.lists, self.asked);
            self.asked += 1;
            anyhow::ensure!(self.asked > self.unread, "no app is in front");
            Ok(list)
        }
        fn picture(&mut self) -> Result<RgbImage> {
            let shade = Self::next(&self.pictures, self.asked);
            self.asked += 1;
            Ok(RgbImage::from_pixel(
                64,
                40,
                image::Rgb([shade, shade, shade]),
            ))
        }
        fn stopped(&mut self) -> Option<String> {
            (self.stop_after.is_some_and(|n| self.asked >= n)).then(|| "stopped".to_string())
        }
        fn pause(&mut self, time: Duration) {
            self.paused += time;
        }
    }

    fn wait(step: Value) -> Wait {
        parse(&step).unwrap().unwrap()
    }

    fn list(names: &[&str]) -> Value {
        json!({"elements": names.iter().map(|n| json!({"role": "text", "name": n})).collect::<Vec<_>>()})
    }

    #[test]
    fn only_a_complete_wait_is_accepted() {
        assert!(parse(&json!({"type": "click"})).is_none());
        for bad in [
            json!({"type": "wait"}),
            json!({"type": "wait", "seconds": 0}),
            json!({"type": "wait", "seconds": 61}),
            json!({"type": "wait", "seconds": 1.5}),
            json!({"type": "wait", "name": "a", "still": true}),
        ] {
            assert!(parse(&bad).unwrap().is_err(), "{bad}");
        }
        assert_eq!(
            wait(json!({"type": "wait", "name": "Inbox"}))
                .limit
                .as_secs(),
            DEFAULT
        );
    }

    #[test]
    fn words_are_waited_for_until_they_show_or_time_is_up() {
        let mut fake = Fake {
            lists: vec![
                list(&["Loading"]),
                list(&["Loading"]),
                list(&["Welcome back, Sam"]),
            ],
            ..Fake::default()
        };
        let found = until(
            &wait(json!({"type": "wait", "name": "welcome back"})),
            &mut fake,
        );
        assert_eq!(found.unwrap(), None);
        assert_eq!(fake.asked, 3);

        let mut fake = Fake {
            lists: vec![list(&["Loading"])],
            ..Fake::default()
        };
        let why = until(
            &wait(json!({"type": "wait", "name": "Done", "seconds": 3})),
            &mut fake,
        );
        assert_eq!(why.unwrap().unwrap(), "\"Done\" had not appeared after 3 s");
        assert!(fake.paused <= Duration::from_secs(4));
    }

    #[test]
    fn a_read_that_fails_is_tried_again_and_is_not_taken_for_gone() {
        let mut fake = Fake {
            lists: vec![list(&["Inbox"])],
            unread: 2,
            ..Fake::default()
        };
        let step = json!({"type": "wait", "name": "Inbox"});
        assert_eq!(until(&wait(step), &mut fake).unwrap(), None);
        assert_eq!(fake.asked, 3);

        let mut fake = Fake {
            lists: vec![list(&[])],
            unread: 2,
            ..Fake::default()
        };
        let step = json!({"type": "wait", "name": "Spinner", "gone": true});
        assert_eq!(until(&wait(step), &mut fake).unwrap(), None);
        assert_eq!(fake.asked, 4);

        let mut fake = Fake {
            lists: vec![list(&[])],
            unread: 99,
            ..Fake::default()
        };
        let why = until(&wait(json!({"type": "wait", "name": "x"})), &mut fake).unwrap_err();
        assert!(format!("{why:#}").contains("still: true"), "{why:#}");
        assert_eq!(fake.asked, MOST_UNREAD);
    }

    #[test]
    fn gone_is_believed_only_twice_running() {
        let mut fake = Fake {
            lists: vec![
                list(&["Spinner"]),
                list(&[]),
                list(&["Spinner"]),
                list(&[]),
                list(&[]),
            ],
            ..Fake::default()
        };
        let step = json!({"type": "wait", "name": "spinner", "gone": true});
        assert_eq!(until(&wait(step), &mut fake).unwrap(), None);
        assert_eq!(fake.asked, 5);
    }

    #[test]
    fn a_still_screen_is_two_looks_that_match_the_one_before() {
        let mut fake = Fake {
            pictures: vec![0, 90, 180, 250, 250, 250],
            ..Fake::default()
        };
        assert_eq!(
            until(&wait(json!({"type": "wait", "still": true})), &mut fake).unwrap(),
            None
        );
        assert_eq!(fake.asked, 6);
    }

    #[test]
    fn stop_ends_a_wait_and_plain_time_is_just_time() {
        let mut fake = Fake {
            lists: vec![list(&[])],
            stop_after: Some(2),
            ..Fake::default()
        };
        let why = until(&wait(json!({"type": "wait", "name": "x"})), &mut fake).unwrap();
        assert_eq!(why.as_deref(), Some("stopped"));
        assert_eq!(fake.asked, 2);

        let mut fake = Fake::default();
        assert_eq!(
            until(&wait(json!({"type": "wait", "seconds": 3})), &mut fake).unwrap(),
            None
        );
        assert_eq!(fake.paused, Duration::from_secs(3));
    }
}
