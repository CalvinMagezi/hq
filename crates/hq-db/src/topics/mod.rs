//! Topics: a view over the messages of the one main chat (`docs/TOPICS_CONTRACT.md`).
//!
//! A topic never moves or copies a message. The tables (`sql/173_topics.sql`) record which messages
//! belong to which topic and which of them the owner folded away. Do not call a topic a thread in
//! code: `chat_threads`, `thread_id` and `/api/threads` already mean chats.
//!
//! * `open_work`: what a topic has left to do, and whether any of it waits on the owner.
//! * [`wire`]: the JSON the routes send and accept, with tests that pin its shape.
//! * [`store`]: topic rows, tags and the wire form of a topic.
//! * [`actions`]: fold, rename, merge, move, keep open, remove, bring back and undo. Each one is a
//!   single transaction that records what it changed, so Undo is exact.
//! * [`view`]: the mixed list a client draws (messages, cards, markers), paged by visible items.
//! * [`initiative`]: starting work on an initiative opens its topic.
//! * [`auto_fold`]: quiet topics fold by themselves once the owner has been away, with no model.
//! * [`settle`]: a topic quiet for a week goes back into the chat under a `#tag` header.
//! * [`seen`]: when the owner last had the chat in front of them.
//! * [`index`]: the short topic list a model is shown each turn.
//! * [`summary`]: a running summary per topic, for the topic page, the card line and the index.
//! * [`loose`]: messages that belong to no topic, for the classifier, and the offer to fold a new subject.
//! * [`read`]: what HQ reads when it opens a topic, and the links a reply keeps to topics it drew on.
//! * [`notes`] and [`note_actions`]: the vault notes and folders a topic holds (`docs/TOPICS_CONTRACT.md` section 10).
//! * [`route`]: which topic an owner's message is about, scored on the device with no model.
//! * [`work`]: work started inside a topic reports into it.
//! * [`quiet`]: topics that went quiet with something still open, for the "Now" suggestions.
//! * [`filing`]: what is sent from inside a topic, and the guard on edits.
//! * [`cascade`]: what deleting messages (an edit or a regenerate) leaves behind.
//! * [`trust`]: which topic names a model may ever be shown.
//! * [`chat`]: a topic's own chat thread, beside the main chat.
//! * [`starters`]: what an opened topic offers the owner to say, worked out with no model call.
//! * [`find`]: which topics words are about, settled ones too.
//! * [`cards`]: the card under a reply that passed work to a topic, or offers to.
//! * [`dispatch`]: a prompt the main chat passed to a topic's chat, until its one-line report back.

pub mod actions;
pub mod auto_fold;
pub mod card;
pub mod cards;
pub mod cascade;
pub mod chat;
pub mod detail;
pub mod dispatch;
pub mod edges;
pub mod filing;
pub mod find;
pub mod index;
pub mod initiative;
pub mod listing;
pub mod loose;
pub mod note_actions;
pub mod note_gate;
pub mod notes;
mod open_work;
pub mod quiet;
pub mod read;
pub mod route;
pub mod search;
pub mod seen;
pub mod settle;
mod snapshot;
pub mod starters;
pub mod store;
pub mod summary;
#[cfg(test)]
pub(crate) mod testkit;
pub mod tidy;
pub mod trust;
pub mod view;
pub mod wire;
pub mod work;

#[cfg(test)]
mod notes_tests;
#[cfg(test)]
mod settled_view_tests;
#[cfg(test)]
mod tests;
