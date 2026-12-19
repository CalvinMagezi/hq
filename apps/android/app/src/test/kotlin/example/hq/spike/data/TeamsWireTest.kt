package example.hq.spike.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** What `GET /api/teams` and the team stop send, read as the phone shows them. */
class TeamsWireTest {
    private val body = """
        {"teams":[{
          "id":"team-1","goal":"\n Audit the vault \nmore","state":"working","live":2,"waiting":1,"member_count":3,
          "rollup_note":null,
          "members":[
            {"id":"lead","label":"Lead","harness":"claude-code","purpose":"planner","working":false,"waiting":false,"lead":true,"status":"running","line":null,"next":null},
            {"id":"w1","label":"Explore notes","harness":"codex","purpose":"explorer","working":true,"waiting":true,"lead":false,"status":"running","line":"Read 12 notes","next":"Write the summary"},
            {"label":"no id, dropped"}
          ]},
          {"label":"no id, dropped"}]}
    """.trimIndent()

    @Test fun aTeamReadsWithItsGoalFirstLineAndItsMembers() {
        val teams = parseTeams(body)
        assertEquals(1, teams.size)
        val t = teams[0]
        assertEquals("Audit the vault", t.goal)
        assertEquals("working", t.state)
        assertEquals(2, t.live)
        assertEquals(1, t.waiting)
        assertEquals(3, t.memberCount)
        assertFalse(t.rollupReady)
        assertEquals(listOf("lead", "w1"), t.members.map { it.id })
        assertTrue(t.members[0].lead)
        assertEquals("", t.members[0].line)
        assertEquals("Read 12 notes", t.members[1].line)
        assertEquals("Write the summary", t.members[1].next)
        assertTrue(t.members[1].waiting)
    }

    @Test fun noTeamsAndMissingFieldsReadAsEmptyNotAsAFailure() {
        assertEquals(emptyList<TeamInfo>(), parseTeams("""{"teams":[]}"""))
        assertEquals(emptyList<TeamInfo>(), parseTeams("{}"))
        val bare = parseTeams("""{"teams":[{"id":"t"}]}""").single()
        assertEquals("", bare.goal)
        assertEquals("quiet", bare.state)
        assertEquals(0, bare.live)
    }

    @Test fun aStopReportsWhatEndedAndHowManyCouldNotBeReached() {
        val done = parseTeamStop("""{"team":"t","helpers_stopped":3,"runs_cancelled":2,"failed":["a","b"]}""")
        assertEquals(TeamStop(3, 2, 2), done)
        assertEquals(TeamStop(0, 0, 0), parseTeamStop("{}"))
    }
}
