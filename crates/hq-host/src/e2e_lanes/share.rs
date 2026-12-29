//! Several agents on one lane: handing it over, taking turns, watching, and who did what.
//!
//! - Whoever opened the lane owns it and alone may invite. An invite is a random code, good once and
//!   for half an hour. HQ lets its bearer in only after the owner's yes for that agent, to the same
//!   addresses and logins.
//! - One seat holds the wheel. It alone may change anything on the page. Every other seat reads.
//! - Joining, passing the wheel, leaving and each change to the page are written under the name HQ
//!   gave for that seat: names and steps, never typed text or page text.
//! - The owner leaving while somebody else has the wheel hands the lane over to them.
//!
//! The names and holders here all come from HQ, which proves who is calling. Nothing a model writes
//! reaches them.

use super::{Failure, Lane, Lanes, holder_of, now, short};
use serde_json::{Map, Value, json};
use std::time::{Duration, Instant};

/// Seats on one lane, the owner's included.
const MAX_SEATS: usize = 4;
/// Invites waiting to be used at one time.
const MAX_INVITES: usize = 3;
const INVITE_SECS: u64 = 30 * 60;
/// The most steps the record keeps. The oldest go first.
const MAX_DID: usize = 500;

/// The ops of this module, which `e2e.call` answers itself.
pub(super) const OPS: [&str; 6] = ["share", "invite", "join", "pass", "leave", "who"];

/// The ops that change nothing on the page, so a seat without the wheel may make them.
fn reads(op: &str) -> bool {
    matches!(
        op,
        "snapshot" | "diff" | "screenshot" | "log" | "problems" | "usage" | "audit"
    )
}

struct Seat {
    holder: String,
    name: String,
    /// May be handed the wheel.
    may_drive: bool,
}

struct Invite {
    code: String,
    may_drive: bool,
    /// Whoever takes it gets the wheel at once.
    take_over: bool,
    until: Instant,
}

/// Who is on a lane and what each has done.
#[derive(Default)]
pub(super) struct Seats {
    seats: Vec<Seat>,
    /// The holder with the wheel.
    wheel: String,
    invites: Vec<Invite>,
    did: std::collections::VecDeque<(String, String, u64)>,
    /// Who read the page last: what `changes` is measured from is shared, so a second reader makes
    /// it mean nothing to the first.
    read_by: Option<String>,
    /// Why this lane may not be shared, or `None`.
    private: Option<&'static str>,
}

impl Seats {
    pub(super) fn new(holder: &str, name: &str, private: Option<&'static str>) -> Self {
        let mut seats = Self {
            wheel: holder.to_string(),
            private,
            ..Self::default()
        };
        seats.sit(holder, name, true);
        seats
    }

    fn sit(&mut self, holder: &str, name: &str, may_drive: bool) {
        let base = match short(name) {
            n if n.is_empty() => "an agent".to_string(),
            n => n,
        };
        // Two agents can carry one name, and `pass` picks by name.
        let mut name = base.clone();
        let mut n = 1;
        while self.seats.iter().any(|s| s.name == name) {
            n += 1;
            name = format!("{base} {n}");
        }
        self.seats.push(Seat {
            holder: holder.to_string(),
            name,
            may_drive,
        });
    }

    pub(super) fn has(&self, holder: &str) -> bool {
        self.seats.iter().any(|s| s.holder == holder)
    }

    fn name_of(&self, holder: &str) -> String {
        self.seats
            .iter()
            .find(|s| s.holder == holder)
            .map_or_else(|| "somebody who left".to_string(), |s| s.name.clone())
    }

    pub(super) fn record(&mut self, holder: &str, step: &str) {
        if self.did.len() == MAX_DID {
            self.did.pop_front();
        }
        self.did
            .push_back((self.name_of(holder), step.to_string(), now()));
    }

    /// Why `holder` may not send `op` now, or `None`.
    pub(super) fn refusal(&self, holder: &str, op: &str) -> Option<String> {
        if reads(op) || self.wheel == holder {
            return None;
        }
        let with = self.name_of(&self.wheel);
        Some(format!(
            "{with} has the wheel, so you are watching: you can look, take a picture and read what broke. Ask {with} to pass it to you."
        ))
    }

    /// Notes a read of the page by `holder`, and says whether somebody else read it since their
    /// last one.
    pub(super) fn read_after_another(&mut self, holder: &str) -> bool {
        let another = self.read_by.as_deref().is_some_and(|r| r != holder);
        self.read_by = Some(holder.to_string());
        another
    }

    /// Who is here, for `holder` to read.
    fn who(&self, holder: &str, owner: &str) -> Value {
        let seats: Vec<Value> = self
            .seats
            .iter()
            .map(|s| {
                json!({
                    "name": s.name,
                    "owner": s.holder == owner,
                    "may_drive": s.may_drive,
                    "wheel": s.holder == self.wheel,
                    "you": s.holder == holder,
                })
            })
            .collect();
        json!({
            "seats": seats,
            "you_have_the_wheel": self.wheel == holder,
            "you_own_it": owner == holder,
            "did": self.did(),
        })
    }

    pub(super) fn did(&self) -> Vec<Value> {
        self.did
            .iter()
            .map(|(who, step, at)| json!({ "who": who, "step": step, "at": at }))
            .collect()
    }

    /// Whether anybody but the owner was ever on it.
    pub(super) fn shared(&self) -> bool {
        self.seats.len() > 1 || !self.did.iter().all(|d| d.0 == self.seats[0].name)
    }

    /// What the lane's file says of its people.
    pub(super) fn describe(&self, meta: &mut Map<String, Value>) {
        if self.seats.len() > 1 {
            let names: Vec<&str> = self.seats.iter().map(|s| s.name.as_str()).collect();
            meta.insert("people".into(), json!(names));
            meta.insert("wheel".into(), json!(self.name_of(&self.wheel)));
        } else {
            meta.remove("people");
            meta.remove("wheel");
        }
    }

    fn invite(&self, code: &str) -> Result<&Invite, Failure> {
        self.invites
            .iter()
            .find(|i| i.code == code && i.until > Instant::now())
            .ok_or((
                "no_invite",
                "that invite is used, over or wrong: ask for a new one".into(),
            ))
    }
}

fn refused(code: &str, message: impl Into<String>) -> Value {
    json!({ "ok": false, "error": { "code": code, "message": message.into() } })
}

fn done(result: Value) -> Value {
    json!({ "ok": true, "result": result })
}

impl Lanes {
    /// One of [`OPS`] on the lane `p` names. `invite` and `join` are the two a caller who is not on
    /// the lane may make, and only with a code that still stands.
    pub(super) fn seats_call(&self, p: &Value, op: &str) -> Result<Value, Failure> {
        let id = p["lane"].as_str().unwrap_or("");
        let holder = holder_of(p);
        let request = &p["request"];
        let word = |key: &str| request[key].as_str().unwrap_or("").trim().to_string();
        // Lanes still starting count against their owner too. Taken before the map, as everywhere.
        let mut holders: Vec<String> = super::held(&self.opening)
            .values()
            .filter(|o| !o.stopped)
            .map(|o| o.holder.clone())
            .collect();
        let mut map = self.lock();
        holders.extend(
            map.values()
                .filter(|l| l.id != id)
                .map(|l| l.holder.clone()),
        );
        let lane: &mut Lane = map.get_mut(id).ok_or_else(super::no_lane)?;
        let code = word("invite");
        let outsider = !lane.seats.has(holder);
        if outsider && (!matches!(op, "invite" | "join") || lane.seats.invite(&code).is_err()) {
            return Err(super::no_lane());
        }
        let owner = lane.holder.clone();
        let reply = match op {
            "who" => done(lane.seats.who(holder, &owner)),
            "share" => share(lane, holder, &word("role")),
            "invite" => {
                let invite = lane.seats.invite(&code)?;
                let role = match (invite.take_over, invite.may_drive) {
                    (true, _) => "take_over",
                    (false, true) => "drive",
                    (false, false) => "watch",
                };
                done(json!({
                    "role": role,
                    "owner": lane.seats.name_of(&owner),
                    "run": lane.run,
                    "already": !outsider,
                }))
            }
            "join" => {
                if !outsider {
                    refused("already_on_it", "you are already on this run")
                } else {
                    let invite = lane.seats.invite(&code)?;
                    let (may_drive, take_over) = (invite.may_drive, invite.take_over);
                    lane.seats.invites.retain(|i| i.code != code);
                    lane.seats.sit(holder, &word("name"), may_drive);
                    lane.seats.record(holder, "joined");
                    if take_over {
                        lane.seats.wheel = holder.to_string();
                        lane.seats.record(holder, "took the wheel");
                    }
                    lane.last_used = Instant::now();
                    done(lane.seats.who(holder, &owner))
                }
            }
            "pass" => pass(lane, holder, &word("to")),
            "leave" => {
                // Counted here, where every lane is in sight: a lane handed over counts as its
                // new owner's.
                let held = |h: &str| holders.iter().filter(|x| *x == h).count();
                leave(lane, holder, &word("who"), held)
            }
            other => refused("bad_request", format!("no op {other}")),
        };
        lane.seats.describe(&mut lane.meta);
        self.write_meta(&lane.meta);
        Ok(reply)
    }
}

fn share(lane: &mut Lane, holder: &str, role: &str) -> Value {
    if lane.holder != holder {
        return refused(
            "not_yours",
            "only whoever started this run can invite to it",
        );
    }
    if let Some(why) = lane.seats.private {
        return refused("private_run", why);
    }
    let (may_drive, take_over) = match role {
        "" | "watch" => (false, false),
        "drive" => (true, false),
        "take_over" => (true, true),
        _ => return refused("bad_request", "role is watch, drive or take_over"),
    };
    lane.seats.invites.retain(|i| i.until > Instant::now());
    if lane.seats.seats.len() + lane.seats.invites.len() >= MAX_SEATS
        || lane.seats.invites.len() >= MAX_INVITES
    {
        return refused(
            "full",
            format!("a run holds {MAX_SEATS} agents, invites waiting included"),
        );
    }
    let code = hex::encode(rand::random::<[u8; 12]>());
    lane.seats.invites.push(Invite {
        code: code.clone(),
        may_drive,
        take_over,
        until: Instant::now() + Duration::from_secs(INVITE_SECS),
    });
    lane.last_used = Instant::now();
    done(json!({ "invite": code, "minutes": INVITE_SECS / 60 }))
}

fn pass(lane: &mut Lane, holder: &str, to: &str) -> Value {
    if lane.seats.wheel != holder && lane.holder != holder {
        return refused(
            "not_yours",
            "only whoever has the wheel, or who started the run, can pass it",
        );
    }
    let to = if to.is_empty() { None } else { Some(to) };
    let next = lane.seats.seats.iter().find(|s| match to {
        Some(name) => s.name.eq_ignore_ascii_case(name),
        // With no name, the owner takes it back.
        None => s.holder == lane.holder,
    });
    let Some(next) = next else {
        return refused("nobody", "nobody on this run has that name: see `who`");
    };
    if !next.may_drive {
        return refused("watcher", format!("{} was invited to watch", next.name));
    }
    let (next, name) = (next.holder.clone(), next.name.clone());
    if next != lane.seats.wheel {
        lane.seats
            .record(holder, &format!("passed the wheel to {name}"));
        lane.seats.wheel = next;
    }
    lane.last_used = Instant::now();
    done(lane.seats.who(holder, &lane.holder))
}

fn leave(lane: &mut Lane, holder: &str, who: &str, held: impl Fn(&str) -> usize) -> Value {
    let leaving = if who.is_empty() {
        holder.to_string()
    } else {
        let Some(seat) = lane
            .seats
            .seats
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(who))
        else {
            return refused("nobody", "nobody on this run has that name: see `who`");
        };
        seat.holder.clone()
    };
    if leaving != holder && lane.holder != holder {
        return refused(
            "not_yours",
            "only whoever started the run can remove others",
        );
    }
    if leaving == lane.holder {
        let next = lane.seats.wheel.clone();
        if next == leaving {
            return refused(
                "owner",
                "it is your run: pass the wheel to who should have it and then leave, or finish it",
            );
        }
        if next != super::HQ && held(&next) >= super::MAX_PER_HOLDER {
            return refused("too_many_lanes", "they have as many runs open as one may");
        }
        lane.seats.record(holder, "handed the run over");
        lane.holder = next;
    } else {
        lane.seats.record(&leaving, "left");
        if lane.seats.wheel == leaving {
            lane.seats.wheel = lane.holder.clone();
        }
    }
    lane.seats.seats.retain(|s| s.holder != leaving);
    // Who asked for an invite that still stands may be the one who just went.
    lane.seats.invites.clear();
    lane.last_used = Instant::now();
    done(json!({ "left": true }))
}

#[cfg(test)]
mod tests;
