//! A pass for one program that needs a sign-in of its own, such as the `gws` command: Google's own
//! short key, narrowed to looking, good for at most an hour (`docs/security/LOCKBOX.md`, "Passes").
//!
//! It is the only thing that ever leaves the Lockbox's machine, and it goes to `hq lockbox run`, which
//! puts it in the program's environment. No tool returns one, so no model is handed it. It is not
//! hidden from the program or from whoever runs it: that is why it can only look and soon ends.

use anyhow::Result;
use hq_db::Database;
use hq_lockbox::{Access, Lockbox, Who};
use zeroize::Zeroizing;

use super::{pick, pick_of, sign_in};
use crate::lockbox::door::levels::Theirs;
use crate::lockbox::door::{self, Answer};

/// The JSON-RPC method on the MCP address that answers with one. Not a tool.
pub const METHOD: &str = "hq/lockbox/pass";
/// What the record of uses says about one.
const WHAT: &str = "a pass that only looks, for up to an hour";

pub struct Pass {
    pub token: Zeroizing<String>,
    pub seconds: u64,
}

pub enum Lent {
    Pass(Pass),
    /// A card waits for the owner; ask again.
    Waiting,
    Declined,
}

/// A pass for a caller the gateway named. The first time, the owner is asked.
pub async fn to_caller(
    db: &Database,
    lockbox: &Lockbox,
    actor: &str,
    account: &str,
) -> Result<Lent> {
    let who = door::caller(db, Some(actor))?;
    let theirs = Theirs::of_actor(db, lockbox, Some(actor), false)?;
    let item = pick_of(lockbox, account, &theirs)?;
    match door::ask(db, lockbox, &who, &item, Access::Read)? {
        Answer::Waiting => Ok(Lent::Waiting),
        Answer::No => Ok(Lent::Declined),
        Answer::Yes => lend(lockbox, &who, &item.name).await.map(Lent::Pass),
    }
}

/// A pass for the owner, at a terminal on the machine the Lockbox is on.
pub async fn to_owner(lockbox: &Lockbox, account: &str) -> Result<Pass> {
    lend(lockbox, &Who::Owner, &pick(lockbox, account)?.name).await
}

async fn lend(lockbox: &Lockbox, who: &Who, item: &str) -> Result<Pass> {
    let opened = lockbox.open(item, who, Access::Read, WHAT)?;
    let (token, seconds) = sign_in::looking_pass(&opened).await?;
    Ok(Pass { token, seconds })
}
