//! "Show, do not only tell", decided on the device for asks a picture would serve.
//!
//! A line in the system message was not enough: the owner asked a small model to explain creatively
//! what was different about something, and it wrote headings and an analogy with the canvas right
//! there. So the message is read. An ask to have something explained gets a short per-turn note,
//! with the canvas handed over; one that asks to be shown is also checked at the end of the run, and
//! a reply that is only words is asked once for the picture (`session/second_route.rs`).
//!
//! The only input is the message: no history, usage or model call. English only, like the rest of
//! HQ's wording rules.

/// The tool that draws.
pub(crate) const CANVAS: &str = "canvas";

/// Only the start of a long message is read, so a pasted document does not decide.
const MESSAGE_CHARS: usize = 400;

/// How strongly a message asks to be shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShowAsk {
    /// An explanation or comparison: a picture if the content has a shape.
    Explaining,
    /// Asked to be shown: the reply carries a picture.
    Asked,
}

/// Words that ask for a picture on their own.
const ASKED: &[&str] = &[
    "visually",
    "visualise",
    "visualize",
    "visual explanation",
    "make it visual",
    "illustrate",
    "illustrated",
    "draw me",
    "draw it",
    "draw how",
    "draw a diagram",
    "in pictures",
    "with a picture",
    "as a picture",
    "with a diagram",
    "as a diagram",
    "diagram of",
    "mind map",
    "mindmap",
];

/// Ways of asking for something to be told.
const EXPLAINING: &[&str] = &[
    "explain",
    "explanation",
    "difference between",
    "differences between",
    "what s different",
    "what is different",
    "how does",
    "how do the",
    "how do these",
    "show me how",
    "compare",
    "comparison",
    "walk me through",
    "help me understand",
    "teach me",
    "break down",
    "breakdown",
];

/// "Creatively" asks for a picture only when what follows is telling, not writing a caption.
const TELLING: &[&str] = &[
    "explain",
    "show",
    "describe",
    "present",
    "teach",
    "walk",
    "break",
    "summarise",
    "summarize",
    "compare",
];

/// The owner saying they want words.
const WORDS_ONLY: &[&str] = &[
    "no picture",
    "no pictures",
    "no diagram",
    "no drawing",
    "don t draw",
    "do not draw",
    "without a picture",
    "without a diagram",
    "just text",
    "text only",
    "in words",
    "just tell me",
];

/// Signs of wanting it short, which outweigh a plain "explain" but not an ask to be shown.
const BRIEF: &[&str] = &[
    "briefly",
    "one line",
    "one sentence",
    "short answer",
    "quickly",
    "in short",
    "tldr",
];

/// What `message` asks for, or `None` for most messages.
pub(crate) fn show_ask(message: &str) -> Option<ShowAsk> {
    let start: String = message.chars().take(MESSAGE_CHARS).collect();
    let words: Vec<String> = start
        .to_lowercase()
        .split_whitespace()
        // A link's own words are its address, not the ask.
        .filter(|w| !w.contains("://"))
        .flat_map(|w| w.split(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    let text = format!(" {} ", words.join(" "));
    let says = |phrases: &[&str]| phrases.iter().any(|p| text.contains(&format!(" {p} ")));

    if says(WORDS_ONLY) {
        return None;
    }
    if says(ASKED) || (says(&["creatively", "creative way"]) && says(TELLING)) {
        return Some(ShowAsk::Asked);
    }
    (says(EXPLAINING) && !says(BRIEF)).then_some(ShowAsk::Explaining)
}

/// The per-turn note for `ask`.
pub(crate) fn note(ask: ShowAsk) -> &'static str {
    match ask {
        ShowAsk::Asked => {
            "[HQ] The owner asked to be shown, not only told. Put one picture in this reply with \
             `canvas` `draw`: a <flow>, <mindmap>, <table>, <timeline> or <chart>, or a 3D <model> \
             when the shape is the point. Pick the one idea that matters, and keep the words beside \
             it short."
        }
        ShowAsk::Explaining => {
            "[HQ] If the answer has steps, parts, things side by side or a before and after, show \
             it: one picture with `canvas` `draw`, and fewer words. A one-line answer stays text."
        }
    }
}

/// Said when a run that was asked to show is about to end on words alone.
pub(crate) const DRAW_NOW: &str = "[HQ] The owner asked to be shown and this reply is only words. \
    The owner has already read it, so do not write it again. Draw the one picture that carries its \
    main idea with `canvas` `draw` now, then add one short line saying what it shows. Do not mention \
    this note.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_to_be_shown_are_told_from_asks_to_be_told_and_from_the_rest() {
        for asked in [
            "https://example.com/org/model\n\nCreatively explain to me what's different about this one",
            "Visualise how water gets from the tank to the trough",
            "Show me in a creative way how compost heats up",
            "Draw me the path a parcel takes",
            "Make a mind map of ideas for the fair",
        ] {
            assert_eq!(show_ask(asked), Some(ShowAsk::Asked), "{asked}");
        }
        for told in [
            "Explain how a heat pump works",
            "What’s the difference between these two seed drills?",
            "Compare the two quotes for me",
            "Walk me through setting up the pump",
            "How does drip irrigation save water",
        ] {
            assert_eq!(show_ask(told), Some(ShowAsk::Explaining), "{told}");
        }
        for plain in [
            "Turn the volume down please",
            "Creatively name my goat",
            "Briefly explain that error",
            "Explain it in words, no diagram",
            "Read https://example.com/how-does-it-compare and file it",
            "Fix the visual bug on the sign-in page",
        ] {
            assert_eq!(show_ask(plain), None, "{plain}");
        }
    }

    #[test]
    fn only_the_start_of_a_long_message_is_read() {
        let pasted = format!("File this away.\n{}explain", "word ".repeat(100));
        assert_eq!(show_ask(&pasted), None);
    }
}
