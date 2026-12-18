package example.hq.spike.usage

import android.content.Context

/** The one thing kept about screen time: how far back the owner wants a look to go. No use is stored. */
object UsagePrefs {
    private const val FILE = "usage_view"
    private const val WINDOW = "window"

    fun window(c: Context): UsageWindow = UsageWindow.of(c.getSharedPreferences(FILE, Context.MODE_PRIVATE).getString(WINDOW, null))

    fun setWindow(c: Context, w: UsageWindow) { c.getSharedPreferences(FILE, Context.MODE_PRIVATE).edit().putString(WINDOW, w.id).apply() }
}
