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
        // An address can name an Android user in front (`10@authority`); the system drops that part, so the check does too.
        val who = authority?.lowercase().orEmpty().substringAfterLast('@')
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

    /** Whether a shared file is a recording HQ can try to write out. Some apps name no type, so the file's ending is read then. */
    fun isAudio(mime: String, name: String): Boolean {
        val type = mime.substringBefore(';').trim().lowercase()
        if (type.startsWith("audio/") || type == "application/ogg") return true
        return (type.isEmpty() || type == "application/octet-stream") && name.substringAfterLast('.', "").lowercase() in AUDIO_ENDINGS
    }

    private val AUDIO_ENDINGS = setOf("opus", "ogg", "oga", "m4a", "mp3", "wav", "amr", "aac", "flac")

    /**
     * The message for recordings written out on the phone: the question, then each one's words quoted and named, so a reader of the
     * chat (and the model) can tell what the owner wrote from what was said on a recording.
     */
    fun voiceMessage(question: String, heard: List<Pair<String, String>>, fallback: String, label: (String) -> String): String = buildString {
        append(question.trim().ifEmpty { fallback })
        for ((name, words) in heard) {
            append("\n\n").append(label(name)).append("\n")
            append(words.lines().joinToString("\n") { "> $it" })
        }
    }

    /**
     * Whether shared files may be sent now. A file that failed, is too big or is empty is not sent, so Send waits until the owner has
     * retried or removed it: sending the rest in silence would leave them thinking all of it went.
     */
    internal fun gate(statuses: List<SharedStatus>): SendGate = when {
        SharedStatus.Uploading in statuses || SharedStatus.Listening in statuses -> SendGate.Uploading
        statuses.any { it in STUCK } -> SendGate.Fix
        SharedStatus.Ready in statuses -> SendGate.Go
        else -> SendGate.Nothing
    }

    private val STUCK = setOf(SharedStatus.Failed, SharedStatus.TooBig, SharedStatus.Empty, SharedStatus.NeedsModel, SharedStatus.NoWords, SharedStatus.TooLong)

    /** The message that goes with shared files: what the owner typed, or the fallback line when they typed nothing. */
    fun fileMessage(question: String, fallback: String): String = question.trim().ifEmpty { fallback }
}
