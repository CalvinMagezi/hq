package example.hq.spike.ui.tasks

/**
 * A New task sheet closed with words in it and not added keeps them for the next time the sheet opens, as the Capture sheet does.
 * Adding the task, or opening the sheet with something already in it (a link), leaves nothing kept.
 */
class QuickPark {
    private var parked: QuickState? = null

    /** The sheet is being dismissed with [now] in it. A sheet that is saving, or holds no words, parks nothing. */
    fun closing(now: QuickState?) {
        if (now != null && !now.saving && (now.text.isNotBlank() || now.notes.isNotBlank())) parked = now.copy(error = null)
    }

    /** The sheet is opening with [fresh]: the kept words come back when [fresh] is a blank sheet, once. */
    fun opening(fresh: QuickState): QuickState {
        val kept = parked
        parked = null
        return if (kept != null && fresh.text.isBlank() && fresh.notes.isBlank()) kept else fresh
    }
}
