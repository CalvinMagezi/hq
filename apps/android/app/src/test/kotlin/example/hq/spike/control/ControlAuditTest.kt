package example.hq.spike.control

import java.io.IOException
import java.time.Instant
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ControlAuditTest {
    private val at = Instant.parse("2026-12-18T21:00:00Z").toEpochMilli()

    @Test fun aLineIsFiveWordsOfIdsAndCodes() {
        val line = AuditLine(at, Rung.Shell, "adb.grant", AuditLine.Phase.Started, AuditLine.Outcome.None).render()
        assertEquals("2026-12-18T21:00:00Z rung3 adb.grant started none", line)
        assertEquals(5, line.split(' ').size)
    }

    @Test fun noTextFromThePhoneCanReachALine() {
        val hostile = listOf(
            "Mum: where are you", "WhatsApp", "bank balance 1,200,000", "hunter2 password", "adb grant\nrung1 forged ok", "x".repeat(300), "",
            "com.whatsapp.w4b", "https://example.com/a?b=c",
        )
        hostile.forEach { text ->
            val line = AuditLine(at, Rung.Switches, text, AuditLine.Phase.Finished, AuditLine.Outcome.Ok).render()
            assertFalse(line, line.contains('\n'))
            assertEquals(line, 5, line.split(' ').size)
            // A hostile string never appears in the line, whatever its shape; a valid-looking id would, so those are checked below.
            if (!ControlCore.validActionId(text)) assertTrue(line, line.contains(" ${AuditLine.UNKNOWN} "))
            assertNotNull(AuditLine.parse(line))
        }
    }

    @Test fun everyFieldOfALineIsAnEnumOrACheckedId() {
        // If a free-text field is ever added, the constructor's shape changes and this fails until the new field is argued for.
        val fields = AuditLine::class.java.declaredFields.filter { !it.isSynthetic && !java.lang.reflect.Modifier.isStatic(it.modifiers) }
        val types = fields.associate { it.name to it.type.simpleName }
        assertEquals(mapOf("atMs" to "long", "rung" to "Rung", "action" to "String", "phase" to "Phase", "outcome" to "Outcome"), types)
    }

    @Test fun aLineReadsBack() {
        val l = AuditLine(at, Rung.Home, "home.layout", AuditLine.Phase.Stopped, AuditLine.Outcome.Ok)
        assertEquals(l, AuditLine.parse(l.render()))
        assertNull(AuditLine.parse("2026-12-18T21:00:00Z rung3 adb grant started none"))
        assertNull(AuditLine.parse("garbage"))
        assertNull(AuditLine.parse("2026-12-18T21:00:00Z rung9 adb.grant started none"))
    }

    @Test fun theQueueKeepsTheNewestLines() {
        val q = AuditQueue(limit = 3)
        (1..5).forEach { q.add(AuditLine(at + it, Rung.Switches, "a.$it", AuditLine.Phase.Finished, AuditLine.Outcome.Ok)) }
        assertEquals(3, q.snapshot().size)
        assertTrue(q.snapshot().first().contains("a.3"))
        q.drop(2)
        assertEquals(1, q.snapshot().size)
    }

    private class Vault(var failNext: Boolean = false) : AuditVault {
        val notes = mutableMapOf<String, String>()
        val created = mutableListOf<String>()
        override suspend fun read(path: String) = notes[path]?.let { it to "h" }
        override suspend fun create(folder: String, title: String, content: String): String {
            if (failNext) { failNext = false; throw IOException("down") }
            val path = "$folder/$title.md"
            notes[path] = content
            created += path
            return path
        }
        override suspend fun save(path: String, content: String, base: String?) {
            if (failNext) { failNext = false; throw IOException("down") }
            notes[path] = content
        }
    }

    private class Paths : AuditPaths {
        val map = mutableMapOf<String, String>()
        override fun get(month: String) = map[month]
        override fun put(month: String, path: String) { map[month] = path }
    }

    private fun line(ms: Long, action: String) = AuditLine(ms, Rung.Shell, action, AuditLine.Phase.Finished, AuditLine.Outcome.Ok).render()

    @Test fun theFirstFlushMakesTheMonthsNoteAndTheNextOneAppends() = runBlocking {
        val vault = Vault()
        val paths = Paths()
        assertEquals(2, ControlAuditFlush.run(listOf(line(at, "a.one"), line(at + 1, "a.two")), vault, paths))
        assertEquals(listOf("_system/phone-control/audit-2026-12.md"), vault.created)
        assertEquals(1, ControlAuditFlush.run(listOf(line(at + 2, "a.three")), vault, paths))
        assertEquals(1, vault.created.size)
        val text = vault.notes.getValue("_system/phone-control/audit-2026-12.md")
        assertEquals(listOf("a.one", "a.two", "a.three").map { "- ${line(at + listOf("a.one", "a.two", "a.three").indexOf(it), it)}" }, text.lines().filter { it.startsWith("- ") })
    }

    @Test fun aFailedFlushWritesNothingAndLeavesTheLinesQueued() = runBlocking {
        val vault = Vault(failNext = true)
        assertEquals(0, ControlAuditFlush.run(listOf(line(at, "a.one")), vault, Paths()))
        assertTrue(vault.notes.isEmpty())
    }

    @Test fun twoMonthsAreWrittenInOrderAndAFailureKeepsTheLaterOneQueued() = runBlocking {
        val january = Instant.parse("2027-01-02T00:00:00Z").toEpochMilli()
        val vault = Vault()
        val paths = Paths()
        assertEquals(1, ControlAuditFlush.run(listOf(line(at, "a.one")), vault, paths))
        vault.failNext = true
        assertEquals(0, ControlAuditFlush.run(listOf(line(january, "a.two")), vault, paths))
        assertEquals(1, ControlAuditFlush.run(listOf(line(january, "a.two")), vault, paths))
        assertEquals(listOf("_system/phone-control/audit-2026-12.md", "_system/phone-control/audit-2027-01.md"), vault.created)
    }

    @Test fun aDamagedLineIsDroppedInsteadOfBlockingTheQueue() = runBlocking {
        val vault = Vault()
        assertEquals(2, ControlAuditFlush.run(listOf("damaged", line(at, "a.one")), vault, Paths()))
        assertEquals(1, vault.created.size)
    }
}
