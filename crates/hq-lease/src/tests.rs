//! The cases the brief draws (section 9.2), run with in-process voters and a clock the test moves.
//! The invariant behind all of them is checked at every second: at most one node believes it leads.

use crate::{
    LEASE_MS, Outcome, Proposer, Reply, Request, Role, STEP_DOWN_MS, Voter,
    proposer::RENEW_EVERY_MS,
};

const MAC: usize = 0;
const NOTE: usize = 1;
const EDGE: usize = 2;
const WALL0: u64 = 1_700_000_000_000;

struct Node {
    name: &'static str,
    p: Proposer,
    /// Which voters this node can reach right now (Mac, Note, edge).
    reach: [bool; 3],
    alive: bool,
}

struct Net {
    voters: [Voter; 3],
    voter_up: [bool; 3],
    nodes: Vec<Node>,
    now: u64,
    /// Seconds in which more than one node believed it led. Must stay empty.
    split: Vec<u64>,
}

impl Net {
    fn new() -> Self {
        let node = |name, rank| Node {
            name,
            p: Proposer::new(name, 3, rank),
            reach: [true; 3],
            alive: true,
        };
        Self {
            voters: Default::default(),
            voter_up: [true; 3],
            nodes: vec![
                node("mac", Some(0)),
                node("note", Some(1)),
                node("a32", None),
            ],
            now: 0,
            split: Vec::new(),
        }
    }

    fn node(&mut self, name: &str) -> &mut Node {
        self.nodes.iter_mut().find(|n| n.name == name).unwrap()
    }

    /// One second: every live node ticks and, when a request is due, asks the voters it can reach.
    fn second(&mut self) {
        self.now += 1_000;
        let now = self.now;
        let wall = WALL0 + now;
        for i in 0..self.nodes.len() {
            if !self.nodes[i].alive {
                continue;
            }
            self.nodes[i].p.tick(now);
            let Some(req) = self.nodes[i].p.due(now) else {
                continue;
            };
            let replies: Vec<Option<Reply>> = (0..3)
                .map(|v| {
                    (self.voter_up[v] && self.nodes[i].reach[v])
                        .then(|| self.voters[v].handle(&req, wall).0)
                })
                .collect();
            if let Outcome::Failed { granted } = self.nodes[i].p.step(&req, now, &replies)
                && let Request::Acquire { term, node } = &req
            {
                let back = Request::Release {
                    term: *term,
                    node: node.clone(),
                };
                for v in granted {
                    self.voters[v].handle(&back, wall);
                }
            }
        }
        let leaders = self
            .nodes
            .iter()
            .filter(|n| n.alive && n.p.leads(now))
            .count();
        if leaders > 1 {
            self.split.push(now / 1_000);
        }
    }

    fn run(&mut self, seconds: u64) {
        for _ in 0..seconds {
            self.second();
        }
    }

    fn leader(&self) -> Option<(&'static str, u64)> {
        self.nodes.iter().find_map(|n| match n.p.role() {
            Role::Leader { term } if n.p.leads(self.now) => Some((n.name, term)),
            _ => None,
        })
    }
}

#[test]
fn the_first_node_in_the_order_leads_and_keeps_leading() {
    let mut net = Net::new();
    net.run(600);
    assert_eq!(
        net.leader(),
        Some(("mac", 1)),
        "no churn in ten minutes: still term 1"
    );
    assert!(net.split.is_empty());
}

#[test]
fn the_note_takes_over_when_the_mac_goes_down_and_never_before_the_lease_runs_out() {
    let mut net = Net::new();
    net.run(100);
    net.nodes[0].alive = false;
    net.voter_up[MAC] = false;
    let dead_at = net.now;
    net.run(30);
    assert!(
        net.leader().is_none() || net.leader().unwrap().0 != "note",
        "the lease is still live"
    );
    net.run(120);
    assert_eq!(net.leader(), Some(("note", 2)));
    assert!(net.now - dead_at < 3 * LEASE_MS, "within a few leases");
    assert!(net.split.is_empty());
}

#[test]
fn an_old_leader_that_comes_back_learns_it_lost_and_stays_standby() {
    let mut net = Net::new();
    net.run(100);
    // The Mac is cut off from everything for three minutes, then returns.
    net.node("mac").reach = [false; 3];
    net.run(180);
    assert_eq!(net.leader(), Some(("note", 2)));
    assert_eq!(
        net.node("mac").p.role(),
        Role::Standby,
        "it stepped down on its own"
    );
    net.node("mac").reach = [true; 3];
    net.run(120);
    assert_eq!(net.leader(), Some(("note", 2)), "no automatic move back");
    assert_eq!(net.node("mac").p.highest_seen(), 2);
    assert!(net.split.is_empty());
}

#[test]
fn home_internet_down_mac_and_note_still_make_two_of_three() {
    let mut net = Net::new();
    net.run(60);
    net.node("mac").reach[EDGE] = false;
    net.node("note").reach[EDGE] = false;
    net.run(600);
    assert_eq!(net.leader(), Some(("mac", 1)));
}

#[test]
fn the_note_down_with_the_internet_up_changes_nothing() {
    let mut net = Net::new();
    net.run(60);
    net.voter_up[NOTE] = false;
    net.nodes[1].alive = false;
    net.run(600);
    assert_eq!(net.leader(), Some(("mac", 1)));
}

#[test]
fn the_note_down_and_the_internet_down_the_mac_steps_down_and_the_phone_takes_over_on_a_tap() {
    let mut net = Net::new();
    net.run(60);
    // The Note dies and the home line drops: the Mac reaches only itself.
    net.voter_up[NOTE] = false;
    net.nodes[1].alive = false;
    net.node("mac").reach = [true, false, false];
    // The phone, away from home, reaches only the edge.
    net.node("a32").reach = [false, false, true];
    net.run(STEP_DOWN_MS / 1_000 + 2);
    assert_eq!(
        net.node("mac").p.role(),
        Role::Standby,
        "one of three is not a seat"
    );
    net.run(300);
    assert!(
        net.leader().is_none(),
        "the phone does not take over by itself"
    );
    net.node("a32").p.take_over();
    net.run(120);
    assert_eq!(net.leader().map(|l| l.0), Some("a32"));
    assert!(net.split.is_empty());
    // A tap is also what keeps it: one vote still renews.
    net.run(600);
    assert_eq!(net.leader().map(|l| l.0), Some("a32"));
}

#[test]
fn a_tap_cannot_pull_the_seat_from_a_leader_the_voters_can_still_hear() {
    let mut net = Net::new();
    net.run(60);
    net.node("a32").p.take_over();
    net.run(300);
    assert_eq!(net.leader(), Some(("mac", 1)));
}

#[test]
fn a_leader_stops_before_any_voter_can_give_its_seat_away() {
    // Cut the leader off right after a renewal and, second by second, compare when it stops
    // believing it leads with when the first voter would grant the seat to someone else.
    let mut net = Net::new();
    net.run(100);
    let now = net.now;
    let last_renewed = net.node("mac").p.leads(now);
    assert!(last_renewed);
    net.node("mac").reach = [false; 3];
    let cut = net.now;
    let mut stopped = None;
    for _ in 0..200 {
        net.second();
        if stopped.is_none() && !net.nodes[0].p.leads(net.now) {
            stopped = Some(net.now - cut);
        }
    }
    let stopped = stopped.unwrap();
    assert!(stopped <= STEP_DOWN_MS, "stopped after {stopped} ms");
    assert!(
        stopped + 30_000 <= LEASE_MS + RENEW_EVERY_MS,
        "a clear margin before the voters can act"
    );
    assert!(net.split.is_empty());
}

#[test]
fn two_nodes_asking_at_once_never_both_lead() {
    let mut net = Net::new();
    net.run(30);
    net.nodes[0].alive = false;
    net.voter_up[MAC] = false;
    // The phone is told to take over at the very time the Note would try.
    net.node("a32").reach = [false, true, true];
    net.node("a32").p.claim();
    for _ in 0..600 {
        net.second();
    }
    assert!(net.leader().is_some());
    assert!(net.split.is_empty(), "split at {:?}", net.split);
}

#[test]
fn a_planned_switch_moves_the_seat_at_once_and_the_next_term_is_higher() {
    let mut net = Net::new();
    net.run(60);
    let release = {
        let now = net.now;
        net.node("mac").p.release(now).unwrap()
    };
    let wall = WALL0 + net.now;
    for v in &mut net.voters {
        assert_eq!(v.handle(&release, wall).0, Reply::Released);
    }
    net.node("note").p.claim();
    net.run(5);
    assert_eq!(net.leader(), Some(("note", 2)));
}

#[tokio::test(start_paused = true)]
async fn the_driver_leads_through_in_process_voters_and_steps_down_when_they_vanish() {
    use crate::{Stance, driver, stance};
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    struct Switchable(Arc<crate::SharedVoter>, Arc<AtomicBool>);
    impl driver::VoterLink for Switchable {
        fn ask<'a>(
            &'a self,
            req: &'a Request,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<Reply>> + Send + 'a>>
        {
            Box::pin(async move { self.1.load(Ordering::SeqCst).then(|| self.0.handle(req)) })
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let up = Arc::new(AtomicBool::new(true));
    let links: Vec<Arc<dyn driver::VoterLink>> = (0..3)
        .map(|i| {
            let store = crate::FileStore::new(dir.path().join(format!("v{i}.json")));
            let voter = Arc::new(crate::SharedVoter::open_on_wall_clock(store).unwrap());
            Arc::new(Switchable(voter, up.clone())) as Arc<dyn driver::VoterLink>
        })
        .collect();
    let handle = driver::spawn("mac", Some(0), links);
    assert_eq!(stance(), Stance::Standby);
    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    assert_eq!(*handle.role().borrow(), Role::Leader { term: 1 });
    assert_eq!(stance(), Stance::Leading(1));

    up.store(false, Ordering::SeqCst);
    tokio::time::sleep(std::time::Duration::from_secs(STEP_DOWN_MS / 1_000 + 5)).await;
    assert_eq!(*handle.role().borrow(), Role::Standby);
    assert_eq!(stance(), Stance::Standby);
    handle.stop();
    assert_eq!(stance(), Stance::Unclustered);
}
