package online.agenthq.home

import java.io.File

internal enum class TodayWidget(val label: Int) {
    Approvals(R.string.widget_approvals),
    Helpers(R.string.widget_running_helpers),
    RecentVault(R.string.widget_recent_vault),
    Calendar(R.string.widget_calendar),
    Suggested(R.string.widget_suggested),
}

/** Which of the Minimal Today widgets the owner has hidden. Absent names stay shown. */
internal data class TodayWidgetVisibility(val hidden: Set<TodayWidget> = emptySet()) {
    fun shows(widget: TodayWidget): Boolean = widget !in hidden

    fun toggle(widget: TodayWidget): TodayWidgetVisibility =
        copy(hidden = if (widget in hidden) hidden - widget else hidden + widget)

    fun encode(): String = TodayWidget.entries.joinToString("\n") {
        "${it.name}=${if (it in hidden) HIDDEN else SHOWN}"
    }

    companion object {
        const val SHOWN = "on"
        const val HIDDEN = "off"

        fun decode(text: String): TodayWidgetVisibility {
            val hidden = HashSet<TodayWidget>()
            text.lineSequence().forEach { line ->
                val name = line.substringBefore('=').trim()
                val value = line.substringAfter('=', "").trim()
                val widget = TodayWidget.entries.firstOrNull { it.name == name } ?: return@forEach
                if (value == HIDDEN) hidden += widget
            }
            return TodayWidgetVisibility(hidden)
        }
    }
}

internal class TodayWidgetStore(filesDir: File) {
    private val file = File(filesDir, FILE)

    fun load(): TodayWidgetVisibility =
        runCatching { TodayWidgetVisibility.decode(file.readText()) }.getOrDefault(TodayWidgetVisibility())

    @Synchronized
    fun save(visibility: TodayWidgetVisibility): Boolean =
        runCatching { writeAtomically(file, visibility.encode()) }.isSuccess

    companion object {
        const val FILE = "home-today-widgets.txt"
    }
}
