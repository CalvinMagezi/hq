package online.agenthq.home

import java.nio.file.Files
import java.time.LocalDateTime
import java.time.ZoneOffset
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class HomeSuggestionsTest {
    private val zone = ZoneOffset.UTC

    private fun at(day: Int, hour: Int, minute: Int = 0): Long =
        LocalDateTime.of(2026, 3, day, hour, minute).toInstant(zone).toEpochMilli()

    private fun log(vararg launches: Pair<String, Long>): LaunchLog =
        launches.fold(LaunchLog()) { log, (id, time) -> log.record(id, time) }

    @Test fun theSameHourOfDayComesFirst() {
        val history = log(
            "news" to at(1, 7), "mail" to at(1, 14), "news" to at(2, 7), "mail" to at(2, 14),
            "mail" to at(3, 14),
        )
        assertEquals(listOf("news", "mail"), history.rank(at(4, 7), zone))
        assertEquals(listOf("mail", "news"), history.rank(at(4, 14), zone))
    }

    @Test fun hoursWrapAroundMidnight() {
        val history = log(
            "night" to at(1, 23), "noon" to at(2, 12), "night" to at(2, 23), "noon" to at(3, 12),
        )
        assertEquals("night", history.rank(at(4, 0), zone).first())
    }

    @Test fun oldHabitsFade() {
        val history = log(
            "old" to at(1, 9), "old" to at(2, 9), "old" to at(3, 9),
            "new" to at(29, 9), "new" to at(30, 9),
        )
        assertEquals("new", history.rank(at(31, 9), zone).first())
    }

    @Test fun oneStrayOpenIsNotAHabit() {
        assertEquals(emptyList<String>(), log("once" to at(1, 9)).rank(at(1, 10), zone))
    }

    @Test fun goingStraightBackIsOneVisit() {
        val history = log("chat" to at(1, 9, 0), "chat" to at(1, 9, 2), "chat" to at(1, 9, 4))
        assertEquals(1, history.launches.size)
        assertEquals(2, history.record("chat", at(1, 9, 30)).launches.size)
    }

    @Test fun theLogStaysSmall() {
        var history = LaunchLog()
        repeat(LAUNCH_LOG_CAP + 50) { history = history.record("app${it % 7}", it * 1_000L) }
        assertEquals(LAUNCH_LOG_CAP, history.launches.size)
        assertEquals(LAUNCH_LOG_CAP, LaunchLog.decode(history.encode()).launches.size)
    }

    @Test fun dockAndMissingAppsAreLeftOut() {
        val installed = listOf("a", "b", "c", "d", "e", "f").associateWith { it }
        val ranked = listOf("gone", "a", "b", "c", "d", "e", "f")
        assertEquals(listOf("a", "c", "d", "e"), suggestedApps(ranked, installed, inDock = setOf("b")))
    }

    @Test fun storeRoundTripsSkipsBadLinesAndForgets() {
        val directory = Files.createTempDirectory("launches").toFile()
        val store = LaunchLogStore(directory)
        assertTrue(store.load().launches.isEmpty())
        val history = log("com.example.mail/.Main" to at(1, 9))
        assertTrue(store.save(history))
        assertEquals(history, store.load())
        directory.resolve(LaunchLogStore.FILE).appendText("\nnot-a-time\tx\n42\n")
        assertEquals(history, store.load())
        assertTrue(store.clear())
        assertTrue(store.load().launches.isEmpty())
        directory.deleteRecursively()
    }
}
