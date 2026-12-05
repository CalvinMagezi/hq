package example.hq.spike.ui.chat

import example.hq.spike.calendar.CalendarStore

/** The row moved on since the card was read: the card is read again and shown as it is now. */
class CardConflict : Exception()

/** The words of the calendar card, from the app's own strings. */
data class CalendarWords(val title: String, val row: String, val noAccess: String, val none: String, val saving: (String) -> String)

/**
 * Cards for settings only the phone holds (`Home::Device`). HQ names them in `meta.settings_cards`; the phone describes and changes
 * them itself, with the same shapes and the same rules as a card from HQ: one row per tap, `expect` checked, an Undo that finds the
 * row as it was left. Nothing here reaches HQ.
 */
object DeviceCards {
    const val CALENDAR = "calendar"
    private const val CALENDAR_ROW = "calendar"
    private const val MORE = "hq://settings/calendar"

    /** Whether the phone, not HQ, holds this card. */
    fun isDevice(id: String): Boolean = id == CALENDAR

    /** The calendar HQ saves events to: one choice among the calendars that can take new events. */
    class Calendar(private val store: CalendarStore, private val get: () -> Long?, private val set: (Long) -> Unit, private val words: CalendarWords) {
        private fun calendars() = if (store.hasPermission()) store.writableCalendars().take(MAX_CALENDARS) else emptyList()

        fun read(): SettingsCard {
            val list = calendars()
            val note = when {
                !store.hasPermission() -> words.noAccess
                list.isEmpty() -> words.none
                else -> null
            }
            if (list.isEmpty()) return SettingsCard(CALENDAR, words.title, emptyList(), note, MORE)
            val chosen = get()?.takeIf { id -> list.any { it.id == id } }?.toString()
            val row = CardRow(CALENDAR_ROW, words.row, null, CardControl.Choice(list.map { CardChoice(it.id.toString(), it.label) }), chosen)
            return SettingsCard(CALENDAR, words.title, listOf(row), null, MORE)
        }

        /** Sets the calendar. Throws [CardConflict] when the row no longer reads what `expect` says; null when the choice is not one HQ may save to. */
        fun apply(key: String, value: Any?, expect: Any?): CardApplied? {
            val before = read()
            val row = before.rows.firstOrNull { it.key == key } ?: return null
            val choice = (row.control as? CardControl.Choice)?.options?.firstOrNull { it.value == value } ?: return null
            if (expect != null && expect != row.value) throw CardConflict()
            if (row.value == choice.value) return CardApplied(before, words.saving(choice.label), null)
            set(choice.value.toLong())
            val after = read()
            if (after.rows.firstOrNull()?.value != choice.value) return null
            val undo = (row.value as? String)?.let { CardUndo(key, it, choice.value) }
            return CardApplied(after, words.saving(choice.label), undo)
        }
    }

    private const val MAX_CALENDARS = 8
}
