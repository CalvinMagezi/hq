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
            """{"items":[{"name":"notes","label":"Notes, work","kind":"api_key","origins":["https://api.example.com"],"send_as":"bearer","on":true,"updated_at":1}],
               "shut":false,"trouble":null,
               "permissions":[{"who":{"agent":"Claude"},"item":"notes","access":"read"},{"who":"hq","item":"notes","access":"change"},{"who":{"agent":"Gemini"},"item":"notes","access":"off"}],
               "uses":[{"at":1,"who":"Claude","item":"notes","what":"GET api.example.com","ok":false}]}""",
        )
        assertEquals(listOf(LockboxItem("notes", "Notes, work", listOf("api.example.com"), true)), box.items)
        assertNull(box.trouble)
        assertEquals(listOf("Claude" to LockboxAccess.Look, "Gemini" to LockboxAccess.Off), box.permissions.map { it.whoName to it.access })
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
}
