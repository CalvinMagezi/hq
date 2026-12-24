package example.hq.spike.ui.inbox

import example.hq.spike.R
import example.hq.spike.ui.shell.Words

/** The chips above the Updates list: everything, or only what came from tasks, from helpers, or from HQ itself. */
enum class UpdateFilter {
    All, Tasks, Helpers, Hq;

    /** The chip's name, with how many updates it holds ("Tasks 2"). */
    fun label(w: Words, count: Int): String = w.s(R.string.search_chip_count, word(w), count)

    /** The chip's name alone. */
    fun word(w: Words): String = w.s(
        when (this) {
            All -> R.string.search_chip_all
            Tasks -> R.string.search_chip_tasks
            Helpers -> R.string.search_chip_helpers
            Hq -> R.string.inbox_chip_hq
        },
    )
}

/**
 * Which chip an update counts under. It reads only what the update already carries, the same three facts the web reads
 * (the source it came from, the screen it links to, and a question from a helper), so both screens give the same counts.
 * Anything unclear is HQ's own.
 */
object UpdateKinds {
    /** The source of a note that a helper session needs a look, written by HQ's session watcher. */
    const val HELPER_SUPERVISOR_SOURCE = "session-supervisor"

    /** The chip [card] counts under: Tasks, Helpers or Hq, never All. */
    fun of(card: InboxCard): UpdateFilter = when {
        card.kind == CardKind.TaskReview || card.sourceTask == InboxWords.TASK_REVIEW_SOURCE || card.link.orEmpty().startsWith("/tasks") -> UpdateFilter.Tasks
        card.kind == CardKind.HelperAsks || card.kind == CardKind.HelperStuck || card.sourceTask == HELPER_SUPERVISOR_SOURCE ||
            card.link.orEmpty().startsWith("/helpers") || card.fromHelper -> UpdateFilter.Helpers
        else -> UpdateFilter.Hq
    }

    /** How many updates each chip holds; All is every update. */
    fun counts(updates: List<InboxCard>): Map<UpdateFilter, Int> {
        val by = updates.groupingBy(::of).eachCount()
        return UpdateFilter.entries.associateWith { if (it == UpdateFilter.All) updates.size else by[it] ?: 0 }
    }

    /**
     * The chips worth showing: All, each kind that holds something, and the one that is on even when its last update has just been
     * cleared. With one kind only there is nothing to choose between, so there are none.
     */
    fun chips(counts: Map<UpdateFilter, Int>, on: UpdateFilter): List<UpdateFilter> {
        val kinds = UpdateFilter.entries.filter { it != UpdateFilter.All && ((counts[it] ?: 0) > 0 || it == on) }
        return if (kinds.size > 1 || on != UpdateFilter.All) listOf(UpdateFilter.All) + kinds else emptyList()
    }

    /** The updates a chip shows, in their own order. */
    fun shown(updates: List<InboxCard>, filter: UpdateFilter): List<InboxCard> =
        if (filter == UpdateFilter.All) updates else updates.filter { of(it) == filter }
}
