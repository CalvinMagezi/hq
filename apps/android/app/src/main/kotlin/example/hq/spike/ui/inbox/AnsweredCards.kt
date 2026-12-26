package example.hq.spike.ui.inbox

/** Cards that left with a tap, while their answer is on its way to HQ: out of the list, and able to come back to their place. */
internal class AnsweredCards {
    private class Left(val ids: List<String>, val at: Int)

    private val left = mutableMapOf<String, Left>()

    /** Every id that left and has not been settled, so a read that still lists one does not put it back. */
    val ids: Set<String> get() = left.values.flatMapTo(mutableSetOf()) { it.ids }

    /** [needs] without [card], remembering where it stood. */
    fun take(needs: List<InboxCard>, card: InboxCard): List<InboxCard> {
        left[card.id] = Left(card.ids, needs.indexOfFirst { it.id == card.id })
        return needs.filter { it.id !in card.ids }
    }

    /** HQ did not take the answer: [needs] with [card] where it was, or null when it never left this list. */
    fun putBack(needs: List<InboxCard>, card: InboxCard): List<InboxCard>? {
        val at = left.remove(card.id)?.at ?: return null
        if (at < 0 || needs.any { it.id == card.id }) return null
        return needs.toMutableList().apply { add(at.coerceAtMost(size), card) }
    }

    /** The answer is settled either way, so reads decide from here. */
    fun done(card: InboxCard) {
        left.remove(card.id)
    }
}
