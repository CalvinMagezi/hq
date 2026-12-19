package example.hq.spike.usage

import java.time.ZoneId
import java.time.ZonedDateTime
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class UsageCoreTest {
    private val own = "online.agenthq.app"
    private val min = 60_000L
    private val rows = listOf(
        AppUse("com.whatsapp", 90 * min),
        AppUse("com.example.bank.mobile", 30 * min),
        AppUse("com.google.android.apps.walletnfcrel", 10 * min),
        AppUse("com.sec.android.app.launcher", 200 * min),
        AppUse("com.android.systemui", 5 * min),
        AppUse("online.agenthq.app", 20 * min),
        AppUse("online.agenthq.home", 40 * min),
        AppUse("org.chromium.chrome", 45 * min),
        AppUse("com.tiny", 30_000L),
    )

    @Test fun theDenyListWinsOverUse() {
        val shown = UsageCore.shown(rows, own, setOf("online.agenthq.home")).map { it.pkg }
        assertEquals(listOf("com.whatsapp", "org.chromium.chrome"), shown)
    }

    @Test fun topIsMostUsedFirstAndBounded() {
        assertEquals(listOf("com.whatsapp"), UsageCore.top(rows, own, 1, setOf("online.agenthq.home")).map { it.pkg })
        assertEquals(135 * min, UsageCore.totalMs(rows, own, setOf("online.agenthq.home")))
    }

    @Test fun aLookStartsAtLocalMidnight() {
        val zone = ZoneId.of("Africa/Kampala")
        val now = ZonedDateTime.of(2026, 12, 10, 15, 30, 0, 0, zone).toInstant().toEpochMilli()
        val today = ZonedDateTime.of(2026, 12, 10, 0, 0, 0, 0, zone).toInstant().toEpochMilli()
        assertEquals(today, UsageCore.fromMs(UsageWindow.Today, now, zone))
        assertEquals(today - 6 * 24 * 60 * 60_000L, UsageCore.fromMs(UsageWindow.Week, now, zone))
    }

    @Test fun timeSplitsIntoHoursAndMinutes() {
        assertEquals(3, UsageCore.hours(200 * min))
        assertEquals(20, UsageCore.minutes(200 * min))
        assertEquals(0, UsageCore.hours(59 * min))
    }

    @Test fun anUnknownWindowReadsAsToday() {
        assertEquals(UsageWindow.Today, UsageWindow.of(null))
        assertEquals(UsageWindow.Week, UsageWindow.of("week"))
        assertTrue(UsageWindow.entries.all { UsageWindow.of(it.id) == it })
    }
}
