package example.hq.spike.ui.settings

import example.hq.spike.data.KnownTool
import example.hq.spike.data.LockboxAccess
import example.hq.spike.data.LockboxCaller
import example.hq.spike.data.LockboxChosen
import example.hq.spike.data.LockboxItem
import example.hq.spike.data.LockboxPermission
import example.hq.spike.data.LockboxState
import example.hq.spike.data.LockboxWho
import java.time.Instant
import java.time.ZoneId
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** The levels as the screens say them; the web's `lockboxLevels.test.ts` holds the same rules. */
class LockboxLevelsTest {
    private val now = Instant.ofEpochSecond(100)
    private val claude = LockboxCaller(LockboxWho("agent", "grant:1"), "Claude", LockboxCaller.Kind.Connection, LockboxAccess.Act, asks = true)
    private val notes = LockboxCaller(LockboxWho("agent", "grant:2"), "ChatGPT", LockboxCaller.Kind.Connection, LockboxAccess.Act, asks = false)
    private val helpers = LockboxCaller(LockboxWho("helpers"), "Coding helpers", LockboxCaller.Kind.Helpers, LockboxAccess.Save, asks = true)
    private val wiki = LockboxItem("wiki", "Wiki", listOf("mcp.wiki.example.com"), true, signIn = true, updatedAt = 10)
    private val key = LockboxItem("weather", "Weather", listOf("api.example.com"), true)
    private val box = LockboxState(listOf(wiki, key), false, null, emptyList(), emptyList(), callers = listOf(claude, notes, helpers))

    @Test fun whatTheOwnerSaidHoldsUntilItsTimeAndTheRestAsksOrIsOff() {
        val said = box.copy(permissions = listOf(LockboxPermission(claude.who, "wiki", LockboxAccess.Save, until = 100), LockboxPermission(helpers.who, "wiki", LockboxAccess.Look, until = 101)))
        assertNull(LockboxLevels.of(said, claude, "wiki", now))
        assertEquals(LockboxAccess.Off, LockboxLevels.of(said, notes, "wiki", now))
        assertEquals(LockboxAccess.Look, LockboxLevels.of(said, helpers, "wiki", now))
        assertEquals(listOf(helpers), LockboxLevels.users(said, "wiki", now))
        assertEquals(listOf(0, 0, 1), box.callers.map { LockboxLevels.count(said, it, now) })
    }

    @Test fun aKeyHasNoSaveAndNobodyGetsMoreThanTheyCanHave() {
        assertEquals(listOf(LockboxAccess.Off, LockboxAccess.Look, LockboxAccess.Act), LockboxLevels.choices(claude, key = true))
        assertEquals(listOf(LockboxAccess.Off, LockboxAccess.Look, LockboxAccess.Save), LockboxLevels.choices(helpers, key = false))
    }

    @Test fun aNewToolStartsOnLookForAppsAndAKeyIsLeftUnsaid() {
        assertEquals(
            listOf(LockboxChosen(claude.who, LockboxAccess.Look), LockboxChosen(notes.who, LockboxAccess.Off), LockboxChosen(helpers.who, LockboxAccess.Off)),
            LockboxLevels.chosen(box.callers, mapOf(notes.who to LockboxAccess.Off), key = false),
        )
        assertEquals(listOf(LockboxChosen(notes.who, LockboxAccess.Off)), LockboxLevels.chosen(box.callers, emptyMap(), key = true))
    }

    @Test fun aLevelWithAnEndSaysWhatIsLeftAndTodayEndsAtMidnight() {
        val lasting = box.copy(permissions = listOf(LockboxPermission(claude.who, "wiki", LockboxAccess.Look)))
        assertEquals(LockboxAccess.Look, LockboxLevels.afterEnd(lasting, claude, "wiki", LockboxAccess.Act, now))
        assertNull(LockboxLevels.afterEnd(lasting, claude, "wiki", LockboxAccess.Look, now))
        val ending = box.copy(permissions = listOf(LockboxPermission(claude.who, "wiki", LockboxAccess.Act, until = 200, then = LockboxAccess.Off)))
        assertEquals(LockboxAccess.Off, LockboxLevels.afterEnd(ending, claude, "wiki", LockboxAccess.Look, now))
        assertNull(LockboxLevels.seconds(LockboxLevels.Lasts.Always, now))
        assertEquals(3600L, LockboxLevels.seconds(LockboxLevels.Lasts.Today, Instant.parse("2026-01-01T23:00:00Z"), ZoneId.of("UTC")))
        assertEquals(60L, LockboxLevels.seconds(LockboxLevels.Lasts.Today, Instant.parse("2026-01-01T23:59:59Z"), ZoneId.of("UTC")))
    }

    @Test fun oneTheOwnerStoppedStartsOffOnTheNextToolOrKey() {
        val stopped = claude.copy(shutOut = true)
        assertEquals(listOf(LockboxChosen(claude.who, LockboxAccess.Off)), LockboxLevels.chosen(listOf(stopped), emptyMap(), key = false))
        assertEquals(listOf(LockboxChosen(claude.who, LockboxAccess.Off)), LockboxLevels.chosen(listOf(stopped), emptyMap(), key = true))
    }

    @Test fun aSignInIsDoneWhenTheRightOneIsThere() {
        val new = wiki.copy(name = "tasks", updatedAt = 20)
        // HQ renewing another one meanwhile is not the owner's sign-in.
        assertNull(LockboxLevels.finished(LockboxLevels.UnderWay(box.items, ""), listOf(wiki.copy(updatedAt = 30), key)))
        assertEquals("tasks", LockboxLevels.finished(LockboxLevels.UnderWay(box.items, ""), box.items + new))
        assertNull(LockboxLevels.finished(LockboxLevels.UnderWay(box.items, "wiki"), box.items + new))
        assertEquals("wiki", LockboxLevels.finished(LockboxLevels.UnderWay(box.items, "wiki"), listOf(wiki.copy(updatedAt = 30))))
    }

    @Test fun aToolThatIsThereIsNotOfferedAndAPasswordForOneOffersIt() {
        val known = listOf(KnownTool("Wiki", "https://mcp.wiki.example.com/mcp"), KnownTool("Boards", "https://mcp.boards.example.com/mcp"))
        val login = LockboxItem("boards", "Boards", listOf("boards.example.com"), true, login = true)
        assertEquals(listOf("Boards"), LockboxLevels.toConnect(box.copy(knownTools = known)).map { it.label })
        assertNull(LockboxLevels.instead(box.copy(knownTools = known)))
        assertEquals("Boards", LockboxLevels.instead(box.copy(knownTools = known, items = box.items + login))?.label)
    }

    @Test fun whoReadsWhatAnAppReads() {
        assertEquals(listOf("Anthropic", "OpenAI", "Google", null), listOf("Claude on the web", "ChatGPT", "Gemini", "Phone notes").map(LockboxLevels::company))
        val device = LockboxPermission(LockboxWho("device", "Laptop"), "wiki", LockboxAccess.Look)
        assertEquals(listOf(device), LockboxLevels.others(box.copy(permissions = listOf(device, LockboxPermission(claude.who, "wiki", LockboxAccess.Look)))))
    }
}
