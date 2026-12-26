package example.hq.spike.watches

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.database.ContentObserver
import android.net.Uri
import android.os.BatteryManager
import android.os.Handler
import android.os.HandlerThread
import android.util.Log
import androidx.core.content.ContextCompat
import example.hq.spike.R
import example.hq.spike.ServerHq
import example.hq.spike.data.HqServices
import example.hq.spike.data.HqUnavailable
import example.hq.spike.measure.Counters
import example.hq.spike.measure.DataPurpose
import java.io.IOException
import kotlinx.coroutines.runBlocking
import org.json.JSONObject

/**
 * The phone's side of watches: it asks HQ (on this phone, and the server HQ when there is one) which watches are waiting, turns on
 * the ones only a phone can see, and tells HQ that one happened. Only the watch's id goes back. Everything runs on one thread.
 */
object Watches {
    private const val TAG = "HQWATCH"
    private const val SYNC_MS = 15 * 60_000L
    private const val POKE_MS = 3_000L
    private const val SMS_SETTLE_MS = 1_500L
    private const val GAP_MS = 60_000L
    private const val SERVER_TIMEOUT_MS = 10_000

    @Volatile private var engine: Engine? = null

    /** Starts the watch thread; safe to call again. */
    @JvmStatic
    @Synchronized
    fun start(context: Context) {
        if (engine == null) engine = Engine(context.applicationContext).also { it.later(0) { it.sync() } }
    }

    @JvmStatic
    @Synchronized
    fun stop() {
        engine?.close()
        engine = null
    }

    /** Something may have changed on HQ: look again shortly. Does nothing while the thread is not running. */
    @JvmStatic
    fun poke() {
        engine?.look()
    }

    /** The owner's tap: turns on the watch for the rule they were shown. */
    fun turnOn(context: Context, key: String, spec: String) {
        start(context)
        engine?.let { e -> e.now { e.arm(key, spec) } }
    }

    /** Every watch HQ lists, for the settings page. Network work: call it off the main thread. Null when no HQ answered. */
    fun all(context: Context): List<WatchRow>? {
        val app = context.applicationContext
        val rows = listOf(false, true).filter { !it || ServerHq.current(app) != null }.map { server ->
            runCatching { WatchRow.parse(read(app, server), server) }.getOrNull()
        }
        val answered = rows.filterNotNull()
        return if (answered.isEmpty()) null else answered.flatten()
    }

    /** Whether a tap on this phone turned the watch on for the rule it has now. */
    fun isOn(context: Context, key: String): Boolean {
        val store = WatchStore(context)
        return store.watches().any { it.key == key && store.armed(it) }
    }

    /** The rule this phone holds for a watch, which [turnOn] needs; null before the phone has read the list. */
    fun ruleOf(context: Context, key: String): String? = WatchStore(context).watches().firstOrNull { it.key == key }?.spec

    /** Ends a watch on HQ. Network work. */
    fun end(context: Context, key: String): Boolean {
        val app = context.applicationContext
        val done = post(app, key, "stop")
        poke()
        return done == Sent.Ok
    }

    private enum class Sent { Ok, Refused, Unreachable }

    @Throws(IOException::class)
    private fun read(app: Context, server: Boolean): String {
        if (!server) {
            val client = HqServices.get(app).client
            return runBlocking { client.send(client.authed("/api/watches").build()) { it } }
        }
        val hq = ServerHq.current(app) ?: throw IOException("no server")
        val reply = ServerHq.call(hq.address, "/api/watches", hq.token, null, null, SERVER_TIMEOUT_MS)
        Counters.get(app).addBytes(DataPurpose.ServerChecks, Counters.metered(app), reply.body.length.toLong())
        if (reply.status != 200) throw IOException("server status ${reply.status}")
        return reply.body
    }

    /** Tells the HQ that holds [key] one thing about it. Nothing but the id and the word travels. */
    private fun post(app: Context, key: String, verb: String): Sent {
        val server = key.startsWith(WatchRules.SERVER_PREFIX)
        val path = "/api/watches/${Uri.encode(key.removePrefix(WatchRules.SERVER_PREFIX))}/$verb"
        return try {
            if (!server) {
                val ok = runBlocking { HqServices.get(app).client.postJson(path) }.optBoolean("ok")
                if (ok) Sent.Ok else Sent.Refused
            } else {
                // Signed out of the server, or never signed in: there is no one to tell.
                val hq = ServerHq.current(app) ?: return Sent.Refused
                val reply = ServerHq.call(hq.address, path, hq.token, "{}", null, SERVER_TIMEOUT_MS)
                when {
                    reply.status == 401 || reply.status >= 500 -> Sent.Unreachable
                    reply.status == 200 && runCatching { JSONObject(reply.body).optBoolean("ok") }.getOrDefault(false) -> Sent.Ok
                    else -> Sent.Refused
                }
            }
        } catch (e: HqUnavailable) {
            if (e.status == 0 || e.status == 401 || e.status >= 500) Sent.Unreachable else Sent.Refused
        } catch (e: IOException) {
            Sent.Unreachable
        }
    }

    /** The state behind the watch thread. Only that thread touches it, but for [live], which the notification listener reads. */
    private class Engine(private val app: Context) {
        private val thread = HandlerThread("watches").apply { start() }
        private val handler = Handler(thread.looper)
        private val store = WatchStore(app)
        @Volatile private var live: List<PhoneWatch> = emptyList()
        private val messages = MessageWatch(app, { live }, { work -> now(work) }, ::fire)
        private var smsObserver: ContentObserver? = null
        private var batteryReceiver: BroadcastReceiver? = null
        private val periodic = Runnable { sync() }
        private val smsLook = Runnable { checkSms() }

        fun now(work: () -> Unit) {
            handler.post { guarded(work) }
        }

        fun later(ms: Long, work: () -> Unit) {
            handler.postDelayed({ guarded(work) }, ms)
        }

        fun look() {
            handler.removeCallbacks(periodic)
            handler.postDelayed(periodic, POKE_MS)
        }

        /** A fault here must not take HQ down with it. */
        private fun guarded(work: () -> Unit) {
            try {
                work()
            } catch (e: RuntimeException) {
                Log.w(TAG, "watch work failed: ${e.javaClass.simpleName}")
            }
        }

        fun close() {
            now {
                messages.listen(false)
                smsObserver?.let { app.contentResolver.unregisterContentObserver(it) }
                batteryReceiver?.let { app.unregisterReceiver(it) }
                thread.quitSafely()
            }
        }

        fun sync(): Unit = guarded {
            handler.removeCallbacks(periodic)
            for (server in listOf(false, true)) {
                if (server && ServerHq.current(app) == null) {
                    store.forgetList(true)
                    store.prune(emptySet(), true).forEach { WatchNotices.withdrawAsk(app, it) }
                    continue
                }
                val body = try {
                    read(app, server)
                } catch (e: IOException) {
                    continue
                }
                // Anything but a list is no answer: it must not read as "every watch is gone".
                if (!WatchRules.isList(body)) continue
                store.keepList(server, body)
                store.prune(WatchRules.parse(body, server).map { it.key }.toSet(), server).forEach { WatchNotices.withdrawAsk(app, it) }
            }
            for (w in store.watches().filter { it.readsMessages }) {
                if (store.armed(w)) {
                    WatchNotices.withdrawAsk(app, w.key)
                    if (w.status == WatchRules.WAITING) post(app, w.key, "arm")
                } else if (!store.told(w.key)) {
                    WatchNotices.askToTurnOn(app, w)
                    store.keepTold(w.key)
                }
            }
            apply()
            checkSms()
            flush()
            handler.postDelayed(periodic, SYNC_MS)
        }

        fun arm(key: String, spec: String) {
            val w = store.watches().firstOrNull { it.key == key && it.spec == spec }
            if (w == null) {
                // The rule changed since the notice was shown: ask again with the new one, rather than a tap that does nothing.
                val now = store.watches().firstOrNull { it.key == key }
                if (now != null) WatchNotices.askToTurnOn(app, now) else WatchNotices.withdrawAsk(app, key)
                return
            }
            store.arm(w)
            WatchNotices.withdrawAsk(app, key)
            apply()
            post(app, key, "arm")
            look()
        }

        /** Listens only for what a watch that is on needs. */
        private fun apply() {
            live = store.watches().filter(store::live)
            messages.listen(live.any { it.rule is PhoneRule.App })

            val wantsSms = live.any { it.rule is PhoneRule.Sms } && messages.mayReadSms()
            if (wantsSms) anchorSms()
            if (wantsSms && smsObserver == null) {
                val observer = object : ContentObserver(handler) {
                    override fun onChange(selfChange: Boolean) {
                        handler.removeCallbacks(smsLook)
                        handler.postDelayed(smsLook, SMS_SETTLE_MS)
                    }
                }
                runCatching { app.contentResolver.registerContentObserver(Uri.parse("content://sms"), true, observer) }.onSuccess { smsObserver = observer }
            } else if (!wantsSms) {
                smsObserver?.let { app.contentResolver.unregisterContentObserver(it) }
                smsObserver = null
            }

            val wantsBattery = live.any { it.rule is PhoneRule.Battery }
            if (wantsBattery && batteryReceiver == null) {
                val receiver = object : BroadcastReceiver() {
                    override fun onReceive(context: Context, intent: Intent) = guarded { battery(intent) }
                }
                batteryReceiver = receiver
                // The battery's state is sticky: registering hands over the current reading at once.
                ContextCompat.registerReceiver(app, receiver, IntentFilter(Intent.ACTION_BATTERY_CHANGED), null, handler, ContextCompat.RECEIVER_NOT_EXPORTED)
            } else if (!wantsBattery) {
                batteryReceiver?.let { app.unregisterReceiver(it) }
                batteryReceiver = null
            }
        }

        /**
         * A text watch matches only what arrives from the moment the phone can first read for it: at the tap, or when the access
         * is given later. With no other text watch already looking, the looking starts from there too.
         */
        private fun anchorSms() {
            val texts = live.filter { it.rule is PhoneRule.Sms }
            val new = texts.filter { store.since(it.key) < 0 }
            if (new.isEmpty() && store.smsSeen >= 0) return
            val newest = messages.newestSms()
            if (newest < 0) return
            if (store.smsSeen < 0 || new.size == texts.size) store.smsSeen = newest
            new.forEach { store.keepSince(it.key, newest) }
        }

        private fun checkSms(): Unit = guarded {
            val seen = store.smsSeen
            if (seen >= 0 && live.any { it.rule is PhoneRule.Sms }) {
                val newest = messages.readSms(seen, store::since)
                if (newest != seen) store.smsSeen = newest
            }
        }

        private fun battery(intent: Intent) {
            val scale = intent.getIntExtra(BatteryManager.EXTRA_SCALE, 0)
            val level = intent.getIntExtra(BatteryManager.EXTRA_LEVEL, -1)
            if (scale <= 0 || level < 0) return
            val percent = level * 100 / scale
            val plugged = intent.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0) != 0
            for (w in live) {
                val rule = w.rule as? PhoneRule.Battery ?: continue
                val before = store.battery(w.key)
                val (happened, after) = WatchRules.battery(rule, percent, plugged, before)
                if (after != before) store.keepBattery(w.key, after)
                if (happened && fire(w.key)) {
                    val detail = when (rule.on) {
                        BatteryOn.Low -> app.getString(R.string.watch_fired_battery, percent.toString())
                        BatteryOn.Plugged -> app.getString(R.string.watch_fired_plugged)
                        BatteryOn.Unplugged -> app.getString(R.string.watch_fired_unplugged)
                    }
                    WatchNotices.happened(app, w, detail)
                }
            }
        }

        /**
         * Records that a watch happened and queues the word to HQ, at most once a minute for each watch. False when the watch is
         * over, so a second match in the same look says nothing.
         */
        private fun fire(key: String): Boolean {
            val w = live.firstOrNull { it.key == key } ?: return false
            if (store.ended(key)) return false
            val at = System.currentTimeMillis()
            if (at - store.lastFired(key) !in 0 until GAP_MS) {
                store.keepFired(key, at)
                store.queueReport(key)
            }
            if (!w.repeats) store.end(key)
            now {
                apply()
                flush()
            }
            return true
        }

        private fun flush() {
            for (key in store.unreported()) {
                // HQ counts a firing only for a watch it knows is on, so a tap it has not heard of goes first.
                if (store.watches().any { it.key == key && it.status == WatchRules.WAITING }) post(app, key, "arm")
                if (post(app, key, "fired") != Sent.Unreachable) store.reported(key)
            }
        }
    }
}
