package example.hq.spike.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The Lockbox as `GET /api/lockbox` says it (docs/security/LOCKBOX.md). */
class LockboxWireTest {
    @Test fun theWholeStateReads() {
        val box = parseLockbox(
            """{"items":[{"name":"notes","label":"Notes, work","kind":"api_key","origins":["https://api.example.com"],"send_as":"bearer","on":true,"updated_at":7}],
               "shut":false,"trouble":null,
               "permissions":[{"who":{"agent":"Claude"},"item":"notes","access":"read"},{"who":"hq","item":"notes","access":"change"},{"who":{"agent":"Gemini"},"item":"notes","access":"off"},{"who":{"agent":"New"},"item":"notes","access":"something new"}],
               "uses":[{"at":1,"who":"Claude","item":"notes","what":"GET api.example.com","ok":false}]}""",
        )
        assertEquals(listOf(LockboxItem("notes", "Notes, work", listOf("api.example.com"), true, updatedAt = 7)), box.items)
        assertNull(box.trouble)
        assertEquals(listOf("Claude" to LockboxAccess.Look, "" to LockboxAccess.Save, "Gemini" to LockboxAccess.Off), box.permissions.map { it.who.name to it.access })
        assertFalse(box.uses.single().ok)
        assertEquals("Notes, work", box.labelOf("notes"))
        assertEquals("gone", box.labelOf("gone"))
    }

    @Test fun anEmptyOneReads() {
        val box = parseLockbox("""{"shut":true}""")
        assertTrue(box.shut && box.items.isEmpty() && box.uses.isEmpty() && box.permissions.isEmpty())
    }

    @Test fun aNewKeyNeverPrintsItsValue() {
        assertFalse("sk-test" in NewLockboxKey("notes", "Notes", listOf("api.example.com"), "bearer", mapOf("key" to "sk-test"), false).toString())
    }

    @Test fun whoCanBeGivenALevelReadsAndGoesBackAsItCame() {
        val box = parseLockbox(
            """{"callers":[{"who":{"agent":"grant:1"},"name":"Claude","kind":"connection","max":"act","asks":true},{"who":"helpers","name":"Coding helpers","kind":"helpers","max":"change","asks":true}],
               "permissions":[{"who":"helpers","item":"notes","access":"change","until":5}]}""",
        )
        val (claude, helpers) = box.callers
        assertEquals(LockboxCaller(LockboxWho("agent", "grant:1"), "Claude", LockboxCaller.Kind.Connection, LockboxAccess.Act, true), claude)
        assertEquals("""{"agent":"grant:1"}""", claude.who.wire().toString())
        assertEquals("helpers", helpers.who.wire())
        assertEquals(LockboxPermission(helpers.who, "notes", LockboxAccess.Save, until = 5), box.permissions.single())
    }

    @Test fun aSignInInChromeSaysWhereItStands() {
        assertEquals(LoginRun.Waiting("1", "c", "Sign in?", "To the shop"), parseLoginRun("""{"id":"1","state":"waiting","card":"c","title":"Sign in?","text":"To the shop"}"""))
        assertEquals(listOf(BrowserChoice("laptop", "p1", "Work")), (parseLoginRun("""{"id":"1","state":"choose","choices":[{"computer":"laptop","profile":"p1","label":"Work"}]}""") as LoginRun.Choose).choices)
        assertEquals(LoginRun.Ended("1", true, "Signed in."), parseLoginRun("""{"id":"1","state":"done","message":"Signed in."}"""))
        assertTrue(parseLoginRun("""{"id":"1","state":"signing_in"}""").going)
        assertFalse(parseLoginRun("""{"id":"1","state":"expired"}""").going)
    }

    @Test fun whereAGoogleClientIsReadsAsThePlaces() {
        val found = parseGoogleFound("""{"found": [{"computer": "laptop", "setup": "gws-work"}, {"computer": "native", "setup": "gws"}]}""")
        assertEquals(listOf(GooglePlace("laptop", "gws-work"), GooglePlace("native", "gws")), found)
        assertEquals(listOf(false, true), found.map { it.here })
        assertTrue(parseGoogleFound("{}").isEmpty())
    }
}
