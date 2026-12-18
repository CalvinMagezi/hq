package example.hq.spike.control

import example.hq.spike.home.HqState
import org.json.JSONException
import org.json.JSONObject

/** How [ControlState] is written to a private file and what the launcher is told about it. Pure apart from the file calls in [ControlStore]. */
object ControlWire {
    fun toJson(s: ControlState): String = JSONObject().apply {
        put("on", JSONObject().also { o ->
            s.on.forEach { (rung, g) ->
                o.put(rung.number.toString(), JSONObject().put("who", g.who.name.lowercase()).put("since", g.sinceMs).put("exp", g.expiresAtMs ?: JSONObject.NULL))
            }
        })
        put("acting", JSONObject().also { o -> s.acting.forEach { (id, rung) -> o.put(id, rung.number) } })
        put("stop", s.stopRequested)
    }.toString()

    /** A file that is damaged reads as everything off, which is the safe answer. */
    fun fromJson(text: String): ControlState = try {
        val o = JSONObject(text)
        val on = o.optJSONObject("on") ?: JSONObject()
        val acting = o.optJSONObject("acting") ?: JSONObject()
        ControlState(
            on = on.keys().asSequence().mapNotNull { k ->
                val rung = k.toIntOrNull()?.let(Rung::of) ?: return@mapNotNull null
                val g = on.optJSONObject(k) ?: return@mapNotNull null
                rung to Grant(Who.entries.firstOrNull { it.name.equals(g.optString("who"), true) } ?: Who.Owner, g.optLong("since"), if (g.isNull("exp")) null else g.optLong("exp"))
            }.toMap(),
            acting = acting.keys().asSequence().mapNotNull { id -> Rung.of(acting.optInt(id))?.let { id to it } }.filter { ControlCore.validActionId(it.first) }.toMap(),
            stopRequested = o.optBoolean("stop"),
        )
    } catch (e: JSONException) {
        ControlState()
    }

    /** What the launcher gets: switches and times only. */
    fun facts(s: ControlState): HqState.ControlFacts = HqState.ControlFacts(
        rungs = s.on.keys.map { it.number }.toSet(),
        acting = s.isActing,
        actingRung = s.actingRung?.number,
        expiresAtMs = s.expiresAtMs,
        stopRequested = s.stopRequested,
    )
}
