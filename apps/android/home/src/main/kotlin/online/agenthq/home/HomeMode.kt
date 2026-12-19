package online.agenthq.home

internal const val TODAY_PAGE = 0
internal const val FIRST_HOME_PAGE = TODAY_PAGE + 1

internal fun Int.toHomePage() = this - FIRST_HOME_PAGE
internal fun Int.toPagerPage() = this + FIRST_HOME_PAGE

internal data class ModeVisibility(
    val showIconGrid: Boolean,
    val firstHomePageOnly: Boolean,
    val needsYouFirst: Boolean,
) {
    fun visibleHomePages(layoutPages: Int): Int = if (firstHomePageOnly) 1 else layoutPages

    fun pagerPages(layoutPages: Int, editing: Boolean): Int {
        val addPage = if (editing && !firstHomePageOnly && showIconGrid) 1 else 0
        return visibleHomePages(layoutPages).toPagerPage() + addPage
    }
}

internal fun Mode.visibility(): ModeVisibility = when (this) {
    Mode.Normal -> ModeVisibility(showIconGrid = true, firstHomePageOnly = false, needsYouFirst = false)
    Mode.Focus -> ModeVisibility(showIconGrid = false, firstHomePageOnly = false, needsYouFirst = false)
    Mode.Meeting -> ModeVisibility(showIconGrid = true, firstHomePageOnly = true, needsYouFirst = true)
}
