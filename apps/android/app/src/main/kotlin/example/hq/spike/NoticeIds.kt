package example.hq.spike

/**
 * The numbers of the notices there is only one of. Android replaces a notice with the next one posted under its number, so two that
 * share one wipe each other. All are below [FIRST_HASHED], where the numbers made from an item's id begin.
 */
internal object NoticeIds {
    const val SPEECH_READY = 90
    const val BACKUP = 91
    /** A device asks to pair and waits for its digits. */
    const val PAIR_REQUEST = 95
    const val SERVER_SIGNED_OUT = 96
    /** "N waiting" on a locked phone. */
    const val LOCK_BATCH = 97
    /** The updates and the questions that had no room for a notice of their own. */
    const val UPDATES_FOLDED = 98
    const val NEEDS_FOLDED = 99
    const val FIRST_HASHED = 100

    val all = listOf(SPEECH_READY, BACKUP, PAIR_REQUEST, SERVER_SIGNED_OUT, LOCK_BATCH, UPDATES_FOLDED, NEEDS_FOLDED)
}
