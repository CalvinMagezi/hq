//! Writing one answer: the front voice's words as they come, and the looking up in between.

use super::*;

/// What one answer may do.
pub(super) struct How {
    /// How often it may look something up.
    pub(super) looks: usize,
    pub(super) first_part_chars: usize,
    /// Said when the model writes nothing that can be.
    pub(super) instead: String,
    /// It answers the person, so without a line it can wait.
    pub(super) can_wait: bool,
    /// A look that is already under way, and how long the model is kept waiting for it.
    pub(super) ahead: Option<Ahead>,
    pub(super) ahead_wait: Duration,
    /// Words that ask to go on with an earlier plan.
    pub(super) earlier: Option<String>,
}

fn why(e: &anyhow::Error) -> Slip {
    if e.is::<NoLine>() {
        Slip::NoLine
    } else {
        Slip::NoAnswer
    }
}

/// Writes one answer: says its parts as they come, looks things up in between, and tells when the
/// work is to be handed over.
pub(super) async fn write(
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
        can_wait,
        ahead,
        ahead_wait,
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
    if let Some(mut ahead) = ahead
        && let Some(what) = ahead.found(ahead_wait).await
    {
        let what: String = what.chars().take(FOUND).collect();
        let words = std::mem::take(&mut ahead.words);
        messages.push(Message::new(Role::Assistant, format!("LOOK: {words}")));
        messages.push(front::found_ahead(&words, &what));
        tell(Back::Found { words, what });
    }
    let (mut said, mut handed, mut slip) = (false, false, None);
    let (mut changed, mut answered) = (false, false);
    for round in 0..=looks {
        // Only the very first part may stop at a comma.
        let mut reader = Reader::new(if said { usize::MAX } else { first_part_chars });
        let mut look = None;
        slip = None;
        let asked = timeout(ANSWER_WITHIN, model.write(messages.clone())).await;
        let mut stream = match asked {
            Ok(Ok(stream)) => stream,
            Ok(Err(e)) => {
                slip = Some(why(&e));
                break;
            }
            Err(_) => {
                slip = Some(Slip::NoAnswer);
                break;
            }
        };
        loop {
            let (pieces, over) = match timeout(ANSWER_WITHIN, stream.next()).await {
                Ok(Some(Ok(more))) => (reader.push(&more), false),
                Ok(None) => (reader.finish(), true),
                Ok(Some(Err(e))) => {
                    slip = Some(why(&e));
                    (reader.finish(), true)
                }
                Err(_) => {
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
    let gone = slip == Some(Slip::NoLine);
    if gone && can_wait && !handed {
        // The talk says so itself: it knows whether it has before.
        tell(Back::Over { reply, slip });
        return;
    }
    if gone {
        slip = Some(Slip::NoAnswer);
    }
    if handed && !said {
        tell(part(if changed { PASSING_ON } else { ON_IT }));
    } else if !said {
        slip = Some(Slip::NoAnswer);
        tell(part(&instead));
    }
    tell(Back::Over { reply, slip });
}
