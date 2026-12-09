package example.hq.spike.data

import android.content.Context
import org.json.JSONException
import org.json.JSONObject

/** One line of what a build changed. [area] is `phone`, `desktop`, `engine` or `hq`. */
data class WhatsNewLine(val area: String, val text: String)

data class WhatsNewRelease(val build: Int, val date: String, val lines: List<WhatsNewLine>)

/** What to show when the app opens: the releases newer than the last one closed, and the build to record (null: record nothing yet). */
data class WhatsNewOpen(val show: List<WhatsNewRelease>, val record: Int?)

/**
 * The list a build carries: `/whats-new.json` in the web build, written at release time by `scripts/release/whats_new.py`
 * (docs/WHATS_NEW.md). The web app reads the same file. Its text came from people and models, so it is checked here and only
 * ever shown as plain text.
 */
data class WhatsNewDoc(val build: Int, val releases: List<WhatsNewRelease>) {
    /** Releases newer than [seen], newest first, without the empty ones. */
    fun unseen(seen: Int?): List<WhatsNewRelease> = if (seen == null) emptyList() else releases.filter { it.build > seen && it.lines.isNotEmpty() }

    /**
     * The first run on a phone has nothing to compare with, so it records the build and shows nothing (the list is still in
     * Settings). A build older than the one recorded (HQ was rolled back) records the older one, so the next update shows again.
     */
    fun onOpen(seen: Int?): WhatsNewOpen =
        if (seen == null || seen > build) WhatsNewOpen(emptyList(), build) else WhatsNewOpen(unseen(seen), null)

    companion object {
        val AREAS = listOf("phone", "desktop", "engine", "hq")
        /** The popup lists this many lines; the rest are in Settings. */
        const val POPUP_LINES = 20
        private const val MAX_LINE = 240

        /** The file, or null when it is not the file: an older build has none, and HQ answers an unknown address with its own page. */
        fun parse(text: String): WhatsNewDoc? = try {
            val o = JSONObject(text)
            val build = o.optInt("build", -1)
            val rows = o.optJSONArray("releases")
            if (o.optInt("schema", 0) != 1 || build < 0 || rows == null) null
            else WhatsNewDoc(build, (0 until rows.length()).mapNotNull { rows.optJSONObject(it)?.let(::release) })
        } catch (e: JSONException) {
            null
        }

        private fun release(o: JSONObject): WhatsNewRelease? {
            val build = o.optInt("build", -1)
            val rows = o.optJSONArray("entries")
            if (build < 0 || rows == null) return null
            val lines = (0 until rows.length()).mapNotNull { i ->
                val e = rows.optJSONObject(i) ?: return@mapNotNull null
                val area = e.optString("area")
                val line = e.optString("text").trim().take(MAX_LINE)
                if (area in AREAS && line.isNotEmpty()) WhatsNewLine(area, line) else null
            }
            return WhatsNewRelease(build, o.optString("date"), lines)
        }

        /** The lines of several releases as one list per area in the order phone, desktop, engine, HQ; a line said twice is said once. */
        fun byArea(releases: List<WhatsNewRelease>): List<Pair<String, List<String>>> {
            val seen = HashSet<String>()
            val lines = releases.flatMap { it.lines }.filter { seen.add(it.text.lowercase()) }
            return AREAS.mapNotNull { a -> lines.filter { it.area == a }.map { it.text }.takeIf { it.isNotEmpty() }?.let { a to it } }
        }

        /** Keeps the first [max] lines of [groups] and counts the rest. */
        fun limit(groups: List<Pair<String, List<String>>>, max: Int): Pair<List<Pair<String, List<String>>>, Int> {
            var room = max
            var left = 0
            val kept = ArrayList<Pair<String, List<String>>>()
            for ((area, lines) in groups) {
                val take = lines.take(maxOf(room, 0))
                room -= take.size
                left += lines.size - take.size
                if (take.isNotEmpty()) kept += area to take
            }
            return kept to left
        }
    }
}

/** The last build whose list the owner closed, kept on this phone. */
object WhatsNewSeen {
    private const val PREFS = "hq_whats_new"
    private const val SEEN = "seen"

    fun read(c: Context): Int? = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getInt(SEEN, 0).takeIf { it > 0 }

    fun write(c: Context, build: Int) {
        c.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putInt(SEEN, build).apply()
    }
}
