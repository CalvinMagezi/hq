package example.hq.spike.notifs

import android.content.Context

/**
 * The apps the owner muted: package names, nothing else. A muted app is never held, not even for the moment a notification
 * arrives. This is the only file in the package that touches storage.
 */
object NotifMutes {
    private const val FILE = "notif_mutes"
    private const val KEY = "pkgs"

    private fun prefs(c: Context) = c.applicationContext.getSharedPreferences(FILE, Context.MODE_PRIVATE)

    fun all(c: Context): Set<String> = prefs(c).getStringSet(KEY, emptySet()).orEmpty().toSet()

    /** Package names are dotted machine names; anything else is refused so the list cannot carry a sentence. */
    fun valid(pkg: String): Boolean = PKG.matches(pkg)

    fun mute(c: Context, pkg: String): Boolean {
        if (!valid(pkg)) return false
        prefs(c).edit().putStringSet(KEY, all(c) + pkg).apply()
        NotifStore.forget(pkg)
        return true
    }

    fun unmute(c: Context, pkg: String): Boolean {
        if (!valid(pkg)) return false
        prefs(c).edit().putStringSet(KEY, all(c) - pkg).apply()
        return true
    }

    private val PKG = Regex("^[A-Za-z][A-Za-z0-9_]*(\\.[A-Za-z0-9_]+)+$")
}
