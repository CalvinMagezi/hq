package example.hq.spike.share

/** What another app may hand to HQ's "send to chat" sheet, and how it becomes a chat message. Plain functions so they can be tested. */
object ShareRules {
    const val MAX_FILES = 10
    const val MAX_SELECTION_CHARS = 8_000

    /**
     * Whether a shared address may be read. Only a content address: a file address from another app could point into HQ's own
     * storage, and an address HQ itself serves is not something another app should be able to make HQ upload.
     */
    fun readable(scheme: String?, authority: String?, ownPackage: String): Boolean {
        if (!"content".equals(scheme, ignoreCase = true)) return false
        val who = authority?.lowercase().orEmpty()
        if (who.isEmpty()) return false
        val me = ownPackage.lowercase()
        return who != me && !who.startsWith("$me.")
    }

    /** The shared text cut to a size a chat message can carry, with whether anything was cut off. */
    fun clip(selected: String): Pair<String, Boolean> {
        val text = selected.trim()
        return if (text.length <= MAX_SELECTION_CHARS) text to false else text.take(MAX_SELECTION_CHARS) to true
    }

    /**
     * The message for a selected passage: the question, then the passage quoted and named as text from another app so a reader of the
     * chat (and the model) can tell what the owner wrote from what they selected.
     */
    fun selectionMessage(question: String, selected: String, fallback: String, cutNote: String, label: String): String {
        val (text, cut) = clip(selected)
        val quoted = text.lines().joinToString("\n") { "> $it" }
        val ask = question.trim().ifEmpty { fallback }
        return buildString {
            append(ask).append("\n\n").append(label).append("\n").append(quoted)
            if (cut) append("\n").append(cutNote)
        }
    }

    /** The message that goes with shared files: what the owner typed, or the fallback line when they typed nothing. */
    fun fileMessage(question: String, fallback: String): String = question.trim().ifEmpty { fallback }
}
