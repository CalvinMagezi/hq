package example.hq.spike

import android.app.AlarmManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.PowerManager
import android.os.SystemClock
import android.util.Log
import example.hq.spike.measure.Counters
import example.hq.spike.measure.DataPurpose
import java.io.IOException
import java.net.URL
import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject

/**
 * Wakes the phone at the time a reminder is due. HQ rings a reminder on its own clock, and the phone learns of the ring
 * by asking, from a thread that sleeps between asks; a screen that has been off for a while can hold that thread for
 * minutes. So the phone also keeps one alarm, set for the next reminder it knows of (from its own HQ and from the server HQ),
 * which wakes it just after that time, gets this phone's HQ to ring what is due ([awaitRing]), asks both HQs at once, and, when an
 * HQ cannot be reached, says the reminder itself from what the phone already knew. docs/REMINDERS.md, "On your phone".
 */
object ReminderWake {
    private const val TAG = "HQREMIND"
    private const val PREFS = "reminder_wake"
    private const val DUES = "dues"
    private const val ALARM_REQUEST = 7001
    private const val NOTICE_BASE = 200_000

    /** How long after a reminder's time the server HQ is asked: an older one looks for due reminders every 30 seconds, so by then it has rung. */
    const val LATE_MS = 35_000L

    /** The same for this phone's own HQ, which rings a due reminder as soon as its list is read ([awaitRing]). */
    const val LOCAL_LATE_MS = 2_000L

    /** How long the wake waits for this phone's HQ to ring what is due, and how often it looks. */
    private const val RING_WAIT_MS = 10_000L
    private const val RING_LOOK_MS = 700L

    /** How long the list is trusted before the phone reads it again from the loop that polls for alerts. */
    private const val REFRESH_MS = 5 * 60_000L

    /** An alarm that fired this long after its time (the phone was off) is still shown as the reminder it was for. */
    private const val STALE_MS = 10 * 60_000L
    private const val WAKE_LOCK_MS = 40_000L
    private const val TIMEOUT_MS = 5_000

    const val SOURCE_LOCAL = "local"
    const val SOURCE_SERVER = "server"

    /** One reminder the phone knows is coming: [epoch] is when it next rings in seconds, [source] the HQ that holds it. */
    data class Due(val epoch: Long, val title: String, val source: String) {
        /** When the phone should be awake for it. */
        val wakeAt: Long get() = epoch * 1000 + if (source == SOURCE_SERVER) LATE_MS else LOCAL_LATE_MS
    }

    @Volatile private var lastLocal = -REFRESH_MS
    @Volatile private var lastServer = -REFRESH_MS
    @Volatile private var moved = false

    /** This phone's HQ said something changed, a chat turn perhaps, and a turn is where reminders are made: its list is read again on the next [refresh]. */
    @JvmStatic
    fun hqMoved() {
        moved = true
    }

    /** Whether a list last read at [last] is due another read. Clock time since the phone started, which a change of the phone's clock does not move. */
    internal fun stale(last: Long, now: Long): Boolean = now - last >= REFRESH_MS

    /** The active reminders in a `/api/reminders` reply. A row without a time or an id is skipped. */
    @JvmStatic
    fun parse(body: String, source: String): List<Due> {
        val found: JSONArray? = try { JSONObject(body).optJSONArray("reminders") } catch (e: JSONException) { null }
        val rows = found ?: return emptyList()
        return (0 until rows.length()).mapNotNull { i ->
            val o = rows.optJSONObject(i) ?: return@mapNotNull null
            val epoch = o.optLong("due_epoch", 0L)
            if (epoch <= 0L || o.optString("id").isBlank() || o.optString("status", "active") != "active") null
            else Due(epoch, o.optString("title", ""), source)
        }
    }

    /** When the alarm should go off: just after the first ring still ahead, or null when none is. */
    @JvmStatic
    fun nextWake(dues: List<Due>, nowMs: Long): Long? =
        dues.map { it.wakeAt }.filter { it > nowMs }.minOrNull()

    /** The reminders the alarm that just went off was for: their wake time has come, and not so long ago that they are old news. */
    @JvmStatic
    fun justRung(dues: List<Due>, nowMs: Long): List<Due> =
        dues.filter { val at = it.wakeAt; at <= nowMs + 5_000 && at > nowMs - STALE_MS }

    /** Whether the HQ that holds [due] answered the poll that [answered] describes: bit 1 the phone's own HQ, bit 2 the server's. */
    @JvmStatic
    fun answeredBy(due: Due, answered: Int): Boolean =
        answered and (if (due.source == SOURCE_SERVER) Alerts.SERVER_OK else Alerts.LOCAL_OK) != 0

    /**
     * Reads what is coming from both HQs and sets the alarm. Each is read at most once in five minutes unless [force], except that this
     * phone's own HQ is read again as soon as it said something changed: a reminder set in the chat for ten minutes from now has to have its
     * alarm before the phone is put down. One read at a time, so an older list never replaces a newer one. Never on the main thread.
     */
    @JvmStatic
    @Synchronized
    fun refresh(c: Context, force: Boolean) {
        val now = System.currentTimeMillis()
        val clock = SystemClock.elapsedRealtime()
        val askLocal = force || moved || stale(lastLocal, clock)
        val askServer = force || stale(lastServer, clock)
        if (!askLocal && !askServer) return
        val known = load(c).toMutableList()
        var fresh = emptyList<Due>()
        var read = false
        if (askLocal) try {
            // Lowered before the read, so a change that arrives during it is read next time.
            moved = false
            lastLocal = clock
            val local = readLocal(c)
            fresh = fresh + parse(local, SOURCE_LOCAL)
            read = true
            known.removeAll { it.source == SOURCE_LOCAL }
        } catch (e: IOException) {
            moved = true
            Log.i(TAG, "local reminders not read: ${e.javaClass.simpleName}")
        }
        if (askServer) try {
            lastServer = clock
            val server = readServer(c)
            if (server == null) {
                known.removeAll { it.source == SOURCE_SERVER }
            } else {
                fresh = fresh + parse(server, SOURCE_SERVER)
                known.removeAll { it.source == SOURCE_SERVER }
            }
            read = true
        } catch (e: IOException) {
            Log.i(TAG, "server reminders not read: ${e.javaClass.simpleName}")
        }
        // An HQ that could not be read keeps what the phone knew of it, so the alarm still goes off for it.
        val all = (known + fresh).distinct()
        if (read) save(c, all)
        schedule(c, nextWake(all, now))
    }

    private fun readLocal(c: Context): String {
        val token = HubService.token(c)
        if (!HubService.hqAlive() || !ServerProof.ensure(ServerProof.localBase(), token)) throw IOException("hq is not up yet")
        val h = Loopback.open(URL(ServerProof.localBase() + "/api/reminders?status=active"))
        try {
            h.connectTimeout = TIMEOUT_MS
            h.readTimeout = TIMEOUT_MS
            h.instanceFollowRedirects = false
            h.setRequestProperty("Authorization", "Bearer $token")
            h.setRequestProperty("X-HQ-Client", "android")
            if (h.responseCode != 200) throw IOException("status ${h.responseCode}")
            return h.inputStream.bufferedReader().use { it.readText() }
        } finally {
            h.disconnect()
        }
    }

    /** The server HQ's list, or null when the phone is not signed in to one. */
    private fun readServer(c: Context): String? {
        val server = ServerHq.current(c) ?: return null
        val reply = ServerHq.call(server.address, "/api/reminders?status=active", server.token, null, null, TIMEOUT_MS)
        Counters.get(c).addBytes(DataPurpose.ServerChecks, Counters.metered(c), reply.body.length.toLong())
        if (reply.status != 200) throw IOException("server status ${reply.status}")
        return reply.body
    }

    private fun load(c: Context): List<Due> {
        val text = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getString(DUES, null) ?: return emptyList()
        return try {
            val rows = JSONArray(text)
            (0 until rows.length()).mapNotNull { i -> rows.optJSONObject(i)?.let { Due(it.optLong("e"), it.optString("t"), it.optString("s")) } }
        } catch (e: JSONException) {
            emptyList()
        }
    }

    private fun save(c: Context, dues: List<Due>) {
        val rows = JSONArray()
        dues.forEach { rows.put(JSONObject().put("e", it.epoch).put("t", it.title).put("s", it.source)) }
        c.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putString(DUES, rows.toString()).apply()
    }

    private fun pending(c: Context): PendingIntent =
        PendingIntent.getBroadcast(c, ALARM_REQUEST, Intent(c, ReminderWakeReceiver::class.java), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)

    /** One alarm, replaced each time. Exact when Android allows it (it wakes a phone in Doze); otherwise the closest Android will give. */
    private fun schedule(c: Context, atMs: Long?) {
        val am = c.getSystemService(AlarmManager::class.java) ?: return
        val pi = pending(c)
        if (atMs == null) {
            am.cancel(pi)
            return
        }
        try {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S || am.canScheduleExactAlarms()) am.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, atMs, pi)
            else am.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, atMs, pi)
        } catch (e: SecurityException) {
            // Exact alarms were refused after the check; the inexact one still wakes the phone, later.
            am.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, atMs, pi)
        }
    }

    /**
     * The alarm went off: ask both HQs now, and for a reminder whose HQ could not be reached, show it from what the phone
     * knew. Holds the phone awake for the few seconds the asking takes. Blocks; never on the main thread.
     */
    @JvmStatic
    fun onAlarm(c: Context) {
        val power = c.getSystemService(PowerManager::class.java)
        val lock = power?.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "hq:reminder-wake")?.apply { setReferenceCounted(false); acquire(WAKE_LOCK_MS) }
        try {
            val now = System.currentTimeMillis()
            val ringing = justRung(load(c), now)
            awaitRing(ringing.filter { it.source == SOURCE_LOCAL }, { parse(readLocal(c), SOURCE_LOCAL) }, { Thread.sleep(RING_LOOK_MS) }, SystemClock::elapsedRealtime)
            val answered = Alerts.pollNow(c)
            ringing.filterNot { answeredBy(it, answered) }.forEach { sayItself(c, it) }
            refresh(c, true)
        } finally {
            if (lock?.isHeld == true) lock.release()
        }
    }

    /**
     * Waits until this phone's HQ has rung [due], or [RING_WAIT_MS] at most. HQ keeps its own time on a clock that stands still while the
     * phone sleeps, so a reminder that came due in a pocket has not been rung when the alarm goes off: reading HQ's list tells it so, and
     * the reminder leaves the list (or moves to its next time) once rung. An HQ that cannot be read is left to the caller.
     */
    internal fun awaitRing(due: List<Due>, list: () -> List<Due>, pause: () -> Unit, clock: () -> Long) {
        if (due.isEmpty()) return
        val end = clock() + RING_WAIT_MS
        try {
            while (list().any { it in due } && clock() < end) pause()
        } catch (e: IOException) {
            // The poll that follows finds the same and the phone says the reminder itself.
        }
    }

    /** A reminder that could not be fetched: the phone says it from its own copy. It has no Done or Snooze, because nothing could receive them. */
    private fun sayItself(c: Context, due: Due) {
        val nm = c.getSystemService(android.app.NotificationManager::class.java) ?: return
        for (ch in AlertPoster.channels(c)) nm.createNotificationChannel(ch)
        val shown = AlertPoster.showReminderText(c) && due.title.isNotBlank()
        val title = if (shown) due.title else c.getString(R.string.notice_reminder_title)
        val id = NOTICE_BASE + Math.abs((due.source + due.epoch + due.title).hashCode() % 100_000)
        nm.notify(id, AlertPoster.simpleNotice(c, AlertPoster.NEEDS, title, c.getString(R.string.notice_reminder_body), AlertPoster.open(c), ownWords = shown))
    }
}

/** Receives the alarm [ReminderWake] keeps, and does its asking on a thread of its own. */
class ReminderWakeReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val app = context.applicationContext
        val pending = goAsync()
        Thread {
            try {
                ReminderWake.onAlarm(app)
            } catch (e: Exception) {
                Log.w("HQREMIND", "wake failed: ${e.javaClass.simpleName}")
            } finally {
                pending.finish()
            }
        }.start()
    }
}
