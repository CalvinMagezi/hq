//! The loop that runs a proposer against its voters: asks when a request is due, counts the
//! answers, hands back votes it did not need, steps down when it must, and tells the rest of the
//! process which stance it has. The voters are behind [`VoterLink`], so the same loop runs over
//! iroh streams on the devices and over in-process voters in a test.

use crate::{
    Stance,
    proposer::{Outcome, Proposer, Role},
    proto::{Reply, Request},
    set_stance,
    voter::SharedVoter,
};
use std::{future::Future, pin::Pin, sync::Arc, time::Duration};
use tokio::{
    sync::{mpsc, watch},
    task::JoinHandle,
    time::Instant,
};

/// How long one voter gets to answer a request before it counts as not answering.
pub const ASK_TIMEOUT: Duration = Duration::from_secs(5);
/// How often the loop looks at the clock.
const TICK: Duration = Duration::from_secs(1);

/// One voter, near or far.
pub trait VoterLink: Send + Sync + 'static {
    /// The voter's answer, or `None` when it could not be reached.
    fn ask<'a>(
        &'a self,
        req: &'a Request,
    ) -> Pin<Box<dyn Future<Output = Option<Reply>> + Send + 'a>>;
}

/// A voter in this process (the node votes for itself through this).
pub struct LocalVoter(pub Arc<SharedVoter>);

impl VoterLink for LocalVoter {
    fn ask<'a>(
        &'a self,
        req: &'a Request,
    ) -> Pin<Box<dyn Future<Output = Option<Reply>> + Send + 'a>> {
        Box::pin(async move { Some(self.0.handle(req)) })
    }
}

enum Command {
    TakeOver,
    Release,
}

/// What a running driver lets the rest of the process do.
pub struct Handle {
    role: watch::Receiver<Role>,
    commands: mpsc::UnboundedSender<Command>,
    task: JoinHandle<()>,
}

impl Handle {
    /// The role as it changes.
    pub fn role(&self) -> watch::Receiver<Role> {
        self.role.clone()
    }

    /// The owner's tap: take the seat now, on one vote if that is all that can be had.
    pub fn take_over(&self) {
        let _ = self.commands.send(Command::TakeOver);
    }

    /// Give the seat up (a planned switch). Voters hold the lease open for the new leader to claim.
    pub fn release(&self) {
        let _ = self.commands.send(Command::Release);
    }

    pub fn stop(self) {
        self.task.abort();
        set_stance(Stance::Unclustered);
    }
}

/// Starts the loop. `rank` is this node's place in the failover order, `None` for a node that
/// only takes over when told to.
pub fn spawn(me: impl Into<String>, rank: Option<u32>, voters: Vec<Arc<dyn VoterLink>>) -> Handle {
    let proposer = Proposer::new(me, voters.len(), rank);
    let (role_tx, role) = watch::channel(Role::Standby);
    let (commands, rx) = mpsc::unbounded_channel();
    set_stance(Stance::Standby);
    let task = tokio::spawn(run(proposer, voters, role_tx, rx));
    Handle {
        role,
        commands,
        task,
    }
}

/// Asks every voter at once. A voter that is down costs one [`ASK_TIMEOUT`], not one per voter.
async fn ask_all(voters: &[Arc<dyn VoterLink>], req: &Request) -> Vec<Option<Reply>> {
    let mut set = tokio::task::JoinSet::new();
    for (i, voter) in voters.iter().enumerate() {
        let (voter, req) = (voter.clone(), req.clone());
        set.spawn(async move {
            let reply = tokio::time::timeout(ASK_TIMEOUT, voter.ask(&req))
                .await
                .ok()
                .flatten();
            (i, reply)
        });
    }
    let mut replies = vec![None; voters.len()];
    while let Some(done) = set.join_next().await {
        if let Ok((i, reply)) = done {
            replies[i] = reply;
        }
    }
    replies
}

async fn run(
    mut proposer: Proposer,
    voters: Vec<Arc<dyn VoterLink>>,
    role_tx: watch::Sender<Role>,
    mut commands: mpsc::UnboundedReceiver<Command>,
) {
    let start = Instant::now();
    let now = || start.elapsed().as_millis() as u64;
    loop {
        let tick = tokio::time::sleep(TICK);
        tokio::select! {
            () = tick => {}
            Some(command) = commands.recv() => match command {
                Command::TakeOver => proposer.take_over(),
                Command::Release => {
                    if let Some(req) = proposer.release(now()) {
                        ask_all(&voters, &req).await;
                    }
                }
            },
        }
        proposer.tick(now());
        let at = now();
        if let Some(req) = proposer.due(at) {
            let replies = ask_all(&voters, &req).await;
            match proposer.step(&req, at, &replies) {
                Outcome::Acquired { term } => tracing::info!(term, "this node now leads the hub"),
                Outcome::Lost { newer } => {
                    tracing::warn!(newer, "a newer term was promised: standing down")
                }
                Outcome::Failed { granted } => {
                    // Hand back the votes that were not enough, so they are not held for 90 s for
                    // a leader that does not exist.
                    if let Request::Acquire { term, node } = &req {
                        let give_back = Request::Release {
                            term: *term,
                            node: node.clone(),
                        };
                        for i in granted {
                            let _ = voters[i].ask(&give_back).await;
                        }
                    }
                }
                Outcome::Renewed | Outcome::Missed | Outcome::Idle => {}
            }
        }
        proposer.tick(now());
        publish(&proposer, &role_tx, now());
    }
}

fn publish(proposer: &Proposer, role_tx: &watch::Sender<Role>, now: u64) {
    let role = proposer.role();
    role_tx.send_replace(role);
    set_stance(match role {
        Role::Leader { term } if proposer.leads(now) => Stance::Leading(term),
        _ => Stance::Standby,
    });
}
