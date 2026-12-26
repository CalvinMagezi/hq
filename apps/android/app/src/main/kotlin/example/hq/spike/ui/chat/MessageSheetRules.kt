package example.hq.spike.ui.chat

/** What the long-press sheet offers for one message. Pure, so the rules can be tested without a phone. */
object MessageSheetRules {
    /** A message HQ has saved: it has the server's id. One still on its way, waiting in the outbox or not sent has none. */
    fun saved(m: UiMessage): Boolean = !m.id.startsWith("local-") && !m.sending && !m.queued

    /**
     * Edit and resend replaces a saved question and what came after it. A question that never reached HQ has nothing saved to
     * replace (its own Try again sends it), and sending an edit against its phone-only id would be refused.
     */
    fun canEdit(m: UiMessage, running: Boolean, inTopic: Boolean): Boolean =
        m.speaker == Speaker.User && saved(m) && !running && !inTopic && !m.elsewhere

    fun canRegenerate(m: UiMessage, last: UiMessage?, running: Boolean, inTopic: Boolean): Boolean =
        m.speaker == Speaker.Reply && !running && !inTopic && !m.elsewhere && last?.id == m.id
}
