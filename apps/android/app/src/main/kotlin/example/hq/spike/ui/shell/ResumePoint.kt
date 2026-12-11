package example.hq.spike.ui.shell

import android.content.Context
import android.os.Build

/**
 * Where the owner was when the app went out of sight, kept so an update that closed the app (Android replaces an app by ending
 * it) opens on the same place and the same stretch of the chat instead of the top of Chat. It is used once, and only by the first
 * start after the version changed: an ordinary start, a link or a notice tap never reads it.
 */
object ResumePoint {
    /** The place and, in Chat, the message at the top of the view when the owner was reading back; null when they were at the latest. */
    data class Saved(val place: Place, val anchor: String?)

    private const val PREFS = "resume"
    private const val KEY_PLACE = "place"
    private const val KEY_ANCHOR = "anchor"
    private const val KEY_CODE = "code"
    private const val KEY_AT = "at"

    /** Longer than an update takes; after that it is a different visit and the app opens as it always does. */
    const val MAX_AGE_MS = 6L * 60 * 60 * 1000

    /** Kept current by the chat screen while the owner reads: the message under the top edge, or null at the latest. */
    @Volatile var chatAnchor: String? = null

    /** True only for the first start after the version changed, soon after the place was kept. A clock set back counts as too old. */
    fun shouldResume(savedCode: Long, savedAt: Long, nowCode: Long, now: Long): Boolean =
        savedCode > 0 && nowCode > savedCode && savedAt in 1..now && now - savedAt <= MAX_AGE_MS

    /** The screen left sight: where it was is written down with the version that wrote it. */
    fun keep(c: Context, place: Place, now: Long = System.currentTimeMillis()) {
        c.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
            .putString(KEY_PLACE, place.name).putString(KEY_ANCHOR, if (place == Place.Chat) chatAnchor else null)
            .putLong(KEY_CODE, code(c)).putLong(KEY_AT, now).apply()
    }

    /** What to open now, or null. Reading it clears it, so it is never used twice. */
    fun take(c: Context, now: Long = System.currentTimeMillis()): Saved? {
        val p = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val place = Place.entries.firstOrNull { it.name == p.getString(KEY_PLACE, null) }
        val anchor = p.getString(KEY_ANCHOR, null)?.takeIf { it.isNotBlank() }
        val ok = place != null && shouldResume(p.getLong(KEY_CODE, 0), p.getLong(KEY_AT, 0), code(c), now)
        if (p.contains(KEY_PLACE)) p.edit().clear().apply()
        return if (ok && place != null) Saved(place, anchor) else null
    }

    private fun code(c: Context): Long {
        val info = c.packageManager.getPackageInfo(c.packageName, 0)
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) info.longVersionCode else @Suppress("DEPRECATION") info.versionCode.toLong()
    }
}
