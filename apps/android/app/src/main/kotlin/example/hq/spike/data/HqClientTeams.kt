package example.hq.spike.data

import org.json.JSONObject

// Teams of helpers: `GET /api/teams` and `POST /api/teams/{id}/stop`. The server decides what a team is and whether it works.

/** One helper of a team: a coding-agent session, or one of HQ's own in-process look-ups. */
data class TeamMember(
    val id: String,
    val label: String,
    val harness: String,
    /** What it was started to do: explorer, builder, reviewer. Empty when the server did not say. */
    val purpose: String,
    val working: Boolean,
    val waiting: Boolean,
    val lead: Boolean,
    val status: String,
    /** The first line of what it last said, and its next step; empty when it has written none. */
    val line: String,
    val next: String,
)

data class TeamInfo(
    val id: String,
    /** The team's goal, in HQ's words; empty when it has none. */
    val goal: String,
    /** `working`, `settled` or `quiet`. */
    val state: String,
    /** Helpers working now, and how many of those wait on the owner. */
    val live: Int,
    val waiting: Int,
    val memberCount: Int,
    val members: List<TeamMember>,
    val rollupReady: Boolean,
)

/** What one stop did: how many helpers ended, and how many could not be reached. */
data class TeamStop(val helpersStopped: Int, val runsCancelled: Int, val failed: Int)

internal fun parseTeams(text: String): List<TeamInfo> = JSONObject(text).optJSONArray("teams").objectsLenient().mapNotNull { t ->
    val id = t.optStringOrNull("id") ?: return@mapNotNull null
    val members = t.optJSONArray("members").objectsLenient().mapNotNull { m ->
        val memberId = m.optStringOrNull("id") ?: return@mapNotNull null
        TeamMember(
            id = memberId,
            label = m.optStringOrNull("label").orEmpty(),
            harness = m.optString("harness", ""),
            purpose = m.optStringOrNull("purpose").orEmpty(),
            working = m.optBoolean("working"),
            waiting = m.optBoolean("waiting"),
            lead = m.optBoolean("lead"),
            status = m.optString("status", ""),
            line = m.optStringOrNull("line").orEmpty(),
            next = m.optStringOrNull("next").orEmpty(),
        )
    }
    TeamInfo(
        id = id,
        goal = t.optStringOrNull("goal").orEmpty().lineSequence().map { it.trim() }.firstOrNull { it.isNotEmpty() }.orEmpty(),
        state = t.optString("state", "quiet"),
        live = t.optInt("live"),
        waiting = t.optInt("waiting"),
        memberCount = t.optInt("member_count", members.size),
        members = members,
        rollupReady = !t.optStringOrNull("rollup_note").isNullOrBlank(),
    )
}

internal fun parseTeamStop(text: String): TeamStop {
    val o = JSONObject(text)
    return TeamStop(o.optInt("helpers_stopped"), o.optInt("runs_cancelled"), o.optJSONArray("failed")?.length() ?: 0)
}

/** The teams worth looking at, working ones first. Read with the helpers; the server answers from the registry, asking no computer. */
suspend fun HqClient.teams(): List<TeamInfo> = send(authed("/api/teams").build()) { parseTeams(it) }

/** Ends every running helper of one team. The owner confirmed it on the sheet before this is called. */
suspend fun HqClient.stopTeam(id: String): TeamStop =
    send(authed("/api/teams/${java.net.URLEncoder.encode(id, "UTF-8")}/stop").post(HqClient.EMPTY_JSON).build()) { parseTeamStop(it) }
