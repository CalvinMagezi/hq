package example.hq.spike.modes

import org.json.JSONException
import org.json.JSONObject

/** How [ModeState] and [ModeConfig] sit in private files. A damaged file reads as Normal with nothing started by itself, the safe answer. */
object ModeWire {
    fun stateToJson(s: ModeState): String = JSONObject().apply {
        put("mode", s.mode.id)
        put("source", s.source?.name?.lowercase() ?: JSONObject.NULL)
        put("key", s.key ?: JSONObject.NULL)
        put("since", s.sinceMs)
        put("before", s.before?.let { JSONObject().put("dnd", it.dnd.name).put("ringer", it.ringer.name).put("media", it.media) } ?: JSONObject.NULL)
        put("dismissed", org.json.JSONArray(s.dismissed.toList().takeLast(MAX_DISMISSED)))
    }.toString()

    fun stateFromJson(text: String): ModeState = try {
        val o = JSONObject(text)
        val before = o.optJSONObject("before")?.let { b ->
            val dnd = Dnd.entries.firstOrNull { it.name == b.optString("dnd") }
            val ringer = Ringer.entries.firstOrNull { it.name == b.optString("ringer") }
            if (dnd == null || ringer == null) null else Levels(dnd, ringer, b.optInt("media"))
        }
        val mode = Mode.of(o.optString("mode")) ?: Mode.Normal
        // A mode with nothing to put back cannot be ended cleanly, so it reads as Normal.
        if (mode != Mode.Normal && before == null) ModeState()
        else ModeState(
            mode = mode,
            source = Source.entries.firstOrNull { it.name.equals(o.optString("source"), true) },
            key = if (o.isNull("key")) null else o.optString("key"),
            sinceMs = o.optLong("since"),
            before = before,
            dismissed = o.optJSONArray("dismissed")?.let { a -> (0 until a.length()).map { a.optString(it) }.toSet() } ?: emptySet(),
        )
    } catch (e: JSONException) {
        ModeState()
    }

    fun configToJson(c: ModeConfig): String = JSONObject()
        .put("calendar", c.calendar).put("night", c.night).put("nightStart", c.nightStartMin).put("nightEnd", c.nightEndMin)
        .toString()

    fun configFromJson(text: String): ModeConfig = try {
        val o = JSONObject(text)
        val d = ModeConfig()
        ModeConfig(
            calendar = o.optBoolean("calendar"),
            night = o.optBoolean("night"),
            nightStartMin = o.optInt("nightStart", d.nightStartMin).coerceIn(0, 1439),
            nightEndMin = o.optInt("nightEnd", d.nightEndMin).coerceIn(0, 1439),
        )
    } catch (e: JSONException) {
        ModeConfig()
    }

    private const val MAX_DISMISSED = 20
}
