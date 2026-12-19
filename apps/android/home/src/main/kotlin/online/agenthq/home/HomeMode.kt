package online.agenthq.home

internal const val TODAY_PAGE = 0
internal const val FIRST_HOME_PAGE = TODAY_PAGE + 1
internal const val ALL_APPS_PAGE = TODAY_PAGE + 1

internal val HomeStyle.startPage: Int
    get() = if (this == HomeStyle.Minimal) TODAY_PAGE else FIRST_HOME_PAGE

internal fun Int.toHomePage() = this - FIRST_HOME_PAGE
internal fun Int.toPagerPage() = this + FIRST_HOME_PAGE

internal data class ModeVisibility(
    val showIconGrid: Boolean,
    val firstHomePageOnly: Boolean,
    val needsYouFirst: Boolean,
) {
    fun visibleHomePages(layoutPages: Int, style: HomeStyle): Int = when {
        style == HomeStyle.Minimal -> 0
        firstHomePageOnly -> 1
        else -> layoutPages
    }

    fun pagerPages(layoutPages: Int, editing: Boolean, style: HomeStyle): Int {
        if (style == HomeStyle.Minimal) return ALL_APPS_PAGE + 1
        val addPage = if (editing && !firstHomePageOnly && showIconGrid) 1 else 0
        return visibleHomePages(layoutPages, style).toPagerPage() + addPage
    }
}

internal fun Mode.visibility(): ModeVisibility = when (this) {
    Mode.Normal -> ModeVisibility(showIconGrid = true, firstHomePageOnly = false, needsYouFirst = false)
    Mode.Focus -> ModeVisibility(showIconGrid = false, firstHomePageOnly = false, needsYouFirst = false)
    Mode.Meeting -> ModeVisibility(showIconGrid = true, firstHomePageOnly = true, needsYouFirst = true)
}
