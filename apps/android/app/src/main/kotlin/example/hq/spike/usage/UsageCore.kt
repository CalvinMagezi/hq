package example.hq.spike.usage

import example.hq.spike.voice.ScreenContextRules
import java.time.Instant
import java.time.ZoneId

/**
 * Screen time, on the device only (docs/security/PHONE_CONTROL.md, docs/security/ADOPTION_DATA.md). Nothing in this package
 * touches the network, HQ's client, a log or a file of its own: Android keeps the history, and each look asks Android again.
 * A test (UsageBoundaryTest) fails the build if an import crosses that line.
 */
data class AppUse(val pkg: String, val ms: Long)

/** How far back a look goes. The owner picks; the phone keeps nothing either way. */
enum class UsageWindow(val id: String, val days: Int) {
    Today("today", 1), Week("week", 7);

    companion object {
        fun of(id: String?): UsageWindow = entries.firstOrNull { it.id == id } ?: Today
    }
}

object UsageCore {
    /** Under a minute is noise. */
    const val MIN_MS = 60_000L

    /** What may be shown: apps used for a minute or more, never the app itself, and never the deny list (banks, wallets, money, password managers, system screens). */
    fun shown(rows: List<AppUse>, own: String, skip: Set<String> = emptySet()): List<AppUse> =
        rows.filter { it.ms >= MIN_MS && it.pkg !in skip && !ScreenContextRules.denied(it.pkg, own) }

    fun top(rows: List<AppUse>, own: String, n: Int, skip: Set<String> = emptySet()): List<AppUse> =
        shown(rows, own, skip).sortedByDescending { it.ms }.take(n)

    fun totalMs(rows: List<AppUse>, own: String, skip: Set<String> = emptySet()): Long = shown(rows, own, skip).sumOf { it.ms }

    /** Android keeps use in whole days, so a look starts at local midnight: today, or six days earlier for the week. */
    fun fromMs(window: UsageWindow, nowMs: Long, zone: ZoneId): Long =
        Instant.ofEpochMilli(nowMs).atZone(zone).toLocalDate().minusDays((window.days - 1).toLong()).atStartOfDay(zone).toInstant().toEpochMilli()

    fun hours(ms: Long): Int = (ms / 3_600_000L).toInt()
    fun minutes(ms: Long): Int = ((ms % 3_600_000L) / 60_000L).toInt()
}
