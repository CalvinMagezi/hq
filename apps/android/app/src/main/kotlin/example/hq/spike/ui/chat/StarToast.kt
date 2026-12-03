package example.hq.spike.ui.chat

import android.content.SharedPreferences

/** When starring a message says where it went: for the first few stars on this phone, so the Shelf is found, and never again after that. */
object StarToast {
    /** The toast shows for this many stars. */
    const val LIMIT = 3

    /** [timesShown] is how many times it showed before; a star taken off never shows it. */
    fun shows(timesShown: Int, starredNow: Boolean): Boolean = starredNow && timesShown < LIMIT
}

/** How often the star toast has shown. It lives in this app's own preferences and is read by nothing else, never sent anywhere. */
class StarToastCount(private val prefs: SharedPreferences) {
    fun shown(): Int = try { prefs.getInt(KEY, 0) } catch (e: ClassCastException) { 0 }

    fun record() {
        prefs.edit().putInt(KEY, shown() + 1).apply()
    }

    companion object {
        const val PREFS = "chat_star_toast"
        private const val KEY = "shown"
    }
}
