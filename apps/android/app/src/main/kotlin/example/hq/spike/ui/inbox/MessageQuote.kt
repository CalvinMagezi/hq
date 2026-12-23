package example.hq.spike.ui.inbox

/** The message an approval would send, as its card quotes it: who it goes to and its first two lines. HQ reads it from the request. */
data class MessageQuote(val to: String?, val lines: List<String>, val more: Boolean) {
    /** The lines as the card shows them, with an ellipsis when the message goes on. */
    val shown: String get() = lines.joinToString("\n") + if (more) "…" else ""
}
