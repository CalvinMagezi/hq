package example.hq.spike.hotspot

import android.annotation.SuppressLint
import android.app.AlarmManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.SharedPreferences
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.TetheringManager
import android.net.TrafficStats
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.BatteryManager
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.PowerManager
import android.os.SystemClock
import android.provider.Settings
import android.util.Log
import example.hq.spike.HubService
import example.hq.spike.R
import example.hq.spike.ShellActivity
import java.net.Inet4Address
import java.security.MessageDigest

/**
 * Turns this phone's hotspot on when home Wi-Fi goes and off when it is back, so the computers at home stay reachable
 * through a power cut (docs/POWER_CUTS.md). [HotspotRules] decides; this reads the phone and does it.
 *
 * Off until the owner turns it on, on this phone, while it is on the Wi-Fi to treat as home. Android lets an app with
 * "Modify system settings" start a hotspot on Android 11 to 15, unless the carrier asks for its own check first. From
 * Android 16 only the system may, so the switch is not offered there.
 */
internal object PowerCutHotspot {
    private const val TAG = "HQPOWERCUT"
    private const val PREFS = "power_cut_hotspot"
    private const val CHANNEL = "hq_power_cut"
    private const val NOTE_ID = 74021
    private const val ACTION_LOOK = "online.agenthq.app.action.POWER_CUT_LOOK"
    internal const val ACTION_STOP = "online.agenthq.app.action.POWER_CUT_STOP"

    /** Callbacks for the networks the phone already has arrive at once; this long is enough for all of them. */
    private const val FIRST_LOOK_MS = 5_000L
    private const val SETTLE_EVENTS_MS = 2_000L

    /** How long Android is given to report a hotspot up or down. */
    private const val SWITCH_WAIT_MS = 20_000L
    private const val TRY_UP_MS = 10_000L

    enum class Trial { Worked, AlreadyOn, Refused, LeftOn }

    /** How often an ask from HQ waits for a switch already under way before it gives up. */
    private const val BUSY_TRIES = 8

    private val thread by lazy { HandlerThread("power-cut").apply { start() } }
    private val handler by lazy { Handler(thread.looper) }

    /** Wi-Fi networks the phone is joined to: whether each one's internet works, and its fingerprint. Only touched on [handler]. */
    private class Seen(var online: Boolean = false, var mark: String? = null)
    private val networks = HashMap<Network, Seen>()

    private var app: Context? = null
    private var callback: ConnectivityManager.NetworkCallback? = null
    private var apReceiver: BroadcastReceiver? = null

    /** A trial or a switch is under way: looks wait for it. Only touched on [handler]. */
    private var busy = false

    fun supported(): Boolean = Build.VERSION.SDK_INT in 30..35

    fun allowed(c: Context): Boolean = Settings.System.canWrite(c)

    fun allowIntent(c: Context): Intent =
        Intent(Settings.ACTION_MANAGE_WRITE_SETTINGS, Uri.parse("package:${c.packageName}")).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)

    fun enabled(c: Context): Boolean = prefs(c).getBoolean("enabled", false)

    fun hasHome(c: Context): Boolean = prefs(c).getString("home", null) != null

    /** Saves the Wi-Fi the phone is on now as home. False when it is on none that can be told apart. */
    fun useCurrentWifiAsHome(c: Context): Boolean {
        val cm = c.getSystemService(ConnectivityManager::class.java) ?: return false
        @Suppress("DEPRECATION")
        val wifi = cm.allNetworks.firstOrNull { cm.getNetworkCapabilities(it)?.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) == true }
        val mark = wifi?.let { cm.getLinkProperties(it) }?.let(::mark) ?: return false
        prefs(c).edit().putString("home", mark).putBoolean("atHome", true).apply()
        return true
    }

    fun setEnabled(c: Context, on: Boolean) {
        val context = c.applicationContext
        prefs(context).edit().putBoolean("enabled", on).apply()
        if (on) start(context) else handler.post { look(context) }
    }

    /** Called when the hub service starts. Does nothing until the owner has turned the switch on. */
    fun start(c: Context) {
        if (!supported()) return
        val context = c.applicationContext
        app = context
        if (!enabled(context) && !read(context).ours) return
        handler.post { watch(context) }
    }

    private fun watch(context: Context) {
        if (callback != null) {
            lookSoon(context, SETTLE_EVENTS_MS)
            return
        }
        val cm = context.getSystemService(ConnectivityManager::class.java) ?: return
        val cb = object : ConnectivityManager.NetworkCallback() {
            override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) {
                val seen = networks.getOrPut(network) { Seen() }
                val online = caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED)
                // Signal strength changes arrive here too; only a change of internet is news.
                if (seen.online == online && seen.mark != null) return
                seen.online = online
                lookSoon(context, SETTLE_EVENTS_MS)
            }

            override fun onLinkPropertiesChanged(network: Network, link: LinkProperties) {
                val seen = networks.getOrPut(network) { Seen() }
                val mark = mark(link) ?: return
                if (seen.mark == mark) return
                seen.mark = mark
                lookSoon(context, SETTLE_EVENTS_MS)
            }

            override fun onLost(network: Network) {
                networks.remove(network)
                lookSoon(context, SETTLE_EVENTS_MS)
            }
        }
        val request = NetworkRequest.Builder().addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
            .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET).build()
        try {
            cm.registerNetworkCallback(request, cb, handler)
            callback = cb
        } catch (e: RuntimeException) {
            Log.w(TAG, "could not watch Wi-Fi: ${e.javaClass.simpleName}")
            return
        }
        apReceiver = object : BroadcastReceiver() {
            override fun onReceive(c: Context, i: Intent) = lookSoon(context, SETTLE_EVENTS_MS)
        }.also { receiver ->
            val filter = IntentFilter("android.net.wifi.WIFI_AP_STATE_CHANGED")
            if (Build.VERSION.SDK_INT >= 33) context.registerReceiver(receiver, filter, null, handler, Context.RECEIVER_NOT_EXPORTED)
            else context.registerReceiver(receiver, filter, null, handler)
        }
        lookSoon(context, FIRST_LOOK_MS)
    }

    private fun unwatch(context: Context) {
        callback?.let { cb -> runCatching { context.getSystemService(ConnectivityManager::class.java)?.unregisterNetworkCallback(cb) } }
        callback = null
        apReceiver?.let { runCatching { context.unregisterReceiver(it) } }
        apReceiver = null
        networks.clear()
    }

    private val lookRunnable = Runnable { app?.let(::look) }

    private fun lookSoon(context: Context, inMs: Long) {
        app = context
        handler.removeCallbacks(lookRunnable)
        handler.postDelayed(lookRunnable, inMs)
        // The phone may sleep between a lost Wi-Fi and the look a moment later.
        hold(context, inMs + 5_000)
    }

    private fun look(context: Context) {
        if (busy || !supported()) return
        val on = enabled(context)
        val memory = read(context)
        // Without the callback nothing is known about Wi-Fi, and unknown must never read as gone.
        if (on && callback == null) return watch(context)
        val home = prefs(context).getString("home", null)
        val atHome = networks.values.mapNotNull { it.mark }.let { marks -> if (marks.isEmpty()) memory.atHome else home != null && home in marks }
        val sight = sight(context, wifiNow())
        val step = HotspotRules.step(memory.copy(atHome = atHome), sight, on)
        write(context, step.memory)
        val used = HotspotRules.used(memory, sight.mobileBytes)
        // The rules gave the hotspot up without switching anything: it was already off.
        if (on && memory.ours && !step.memory.ours && step.act == HotspotRules.Act.Nothing && !sight.hotspotOn) {
            if (sight.wifi == HotspotRules.Wifi.None) notices(context)?.cancel(NOTE_ID) else stopped(context, HotspotRules.Why.WifiBack, used)
        }
        when (val act = step.act) {
            HotspotRules.Act.Nothing -> Unit
            HotspotRules.Act.Start -> {
                busy = true
                turnOn(context) { up ->
                    busy = false
                    if (up) note(context, R.string.powercut_note_on_title, context.getString(R.string.powercut_note_on_body), stop = true)
                    else {
                        write(context, HotspotRules.startFailed(read(context), System.currentTimeMillis()))
                        note(context, R.string.powercut_note_on_title, context.getString(R.string.powercut_note_failed))
                    }
                    // Whatever changed while the switch was under way is looked at now.
                    lookSoon(context, SETTLE_EVENTS_MS)
                }
            }
            is HotspotRules.Act.Stop -> {
                busy = true
                turnOff(context) { down ->
                    busy = false
                    if (!down) {
                        // Still ours, so the next look tries again.
                        write(context, read(context).copy(ours = true, lookUntil = null))
                        if (act.why != HotspotRules.Why.Look) note(context, R.string.powercut_channel, context.getString(R.string.powercut_note_stuck))
                        schedule(context, System.currentTimeMillis() + HotspotRules.CHECK_MS)
                    } else {
                        stopped(context, act.why, used)
                        if (act.why != HotspotRules.Why.SwitchedOff) lookSoon(context, SETTLE_EVENTS_MS)
                    }
                }
            }
        }
        schedule(context, step.nextAt)
        if (!on && step.act == HotspotRules.Act.Nothing) unwatch(context)
    }

    private fun wifiNow(): HotspotRules.Wifi = when {
        networks.values.any { it.online } -> HotspotRules.Wifi.Online
        networks.isNotEmpty() -> HotspotRules.Wifi.Joined
        else -> HotspotRules.Wifi.None
    }

    private fun stopped(context: Context, why: HotspotRules.Why, usedBytes: Long?) {
        when (why) {
            HotspotRules.Why.WifiBack -> note(
                context, R.string.powercut_note_back_title,
                if (usedBytes == null) context.getString(R.string.powercut_note_back)
                else context.getString(R.string.powercut_note_back_used, (usedBytes / (1024 * 1024)).toString()),
            )
            HotspotRules.Why.DataLimit -> note(context, R.string.powercut_channel, context.getString(R.string.powercut_note_limit))
            HotspotRules.Why.Battery -> note(context, R.string.powercut_channel, context.getString(R.string.powercut_note_battery))
            // A look for Wi-Fi is silent, and switching the feature off takes its notice with it.
            HotspotRules.Why.Look -> Unit
            HotspotRules.Why.SwitchedOff -> {
                notices(context)?.cancel(NOTE_ID)
                unwatch(context)
            }
        }
    }

    /** The notice's Turn off button. */
    fun ownerStop(c: Context) {
        val context = c.applicationContext
        handler.post {
            // A switch under way would undo this: come back once it has landed.
            if (busy) {
                handler.postDelayed({ ownerStop(context) }, SETTLE_EVENTS_MS)
                return@post
            }
            write(context, HotspotRules.ownerStopped(read(context)))
            turnOff(context) { down ->
                if (down) notices(context)?.cancel(NOTE_ID)
                else note(context, R.string.powercut_channel, context.getString(R.string.powercut_note_stuck))
            }
        }
    }

    /** The owner's ask from HQ, `on`, `off` or `status` (docs/POWER_CUTS.md). [done] runs once, on the look thread. */
    fun ask(c: Context, verb: String, done: (HotspotAsk.Answer) -> Unit) {
        val context = c.applicationContext
        app = context
        hold(context, SWITCH_WAIT_MS + BUSY_TRIES * SETTLE_EVENTS_MS)
        handler.post { answer(context, verb, BUSY_TRIES, done) }
    }

    private fun answer(context: Context, verb: String, tries: Int, done: (HotspotAsk.Answer) -> Unit) {
        fun tell(why: String? = null) {
            val sight = sight(context, wifiNow())
            done(
                HotspotAsk.Answer(
                    why = why,
                    hotspot = sight.hotspotOn,
                    automatic = enabled(context),
                    battery = sight.batteryPercent,
                    charging = sight.charging,
                    wifi = if (callback == null) null else sight.wifi,
                    usedBytes = HotspotRules.used(read(context), sight.mobileBytes),
                ),
            )
        }
        if (!supported()) return tell("unsupported")
        if (verb == HotspotAsk.STATUS) return tell()
        if (!allowed(context)) return tell("not_allowed")
        if (busy) {
            if (tries <= 0) return tell("busy")
            handler.postDelayed({ answer(context, verb, tries - 1, done) }, SETTLE_EVENTS_MS)
            return
        }
        busy = true
        fun end(why: String? = null) {
            busy = false
            tell(why)
            if (enabled(context)) lookSoon(context, SETTLE_EVENTS_MS)
        }
        if (verb == HotspotAsk.OFF) {
            write(context, HotspotRules.ownerStopped(read(context)))
            turnOff(context) { down ->
                if (down) notices(context)?.cancel(NOTE_ID)
                end(if (down) null else "failed")
            }
            return
        }
        val on = enabled(context)
        if (on && callback == null) watch(context)
        val sight = sight(context, wifiNow())
        if (!sight.hotspotOn && HotspotRules.tooLow(sight)) return end("battery")
        val step = HotspotRules.asked(read(context), sight, on)
        write(context, step.memory)
        if (step.act != HotspotRules.Act.Start) return end()
        turnOn(context) { up ->
            if (up) note(context, R.string.powercut_note_on_title, context.getString(R.string.powercut_note_asked), stop = true)
            else write(context, HotspotRules.startFailed(read(context), System.currentTimeMillis()))
            end(if (up) null else "failed")
        }
    }

    /** Turns the hotspot on for a few seconds and off again, to prove this phone lets HQ do both. [done] runs on the look thread. */
    fun tryNow(c: Context, done: (Trial) -> Unit) {
        val context = c.applicationContext
        if (!supported()) return done(Trial.Refused)
        handler.post {
            if (busy || hotspotOn(context)) return@post done(Trial.AlreadyOn)
            busy = true
            hold(context, 2 * SWITCH_WAIT_MS + TRY_UP_MS)
            fun end(trial: Trial) {
                busy = false
                done(trial)
                if (enabled(context)) lookSoon(context, SETTLE_EVENTS_MS)
            }
            turnOn(context) { up ->
                if (!up) end(Trial.Refused)
                else handler.postDelayed({ turnOff(context) { down -> end(if (down) Trial.Worked else Trial.LeftOn) } }, TRY_UP_MS)
            }
        }
    }

    @SuppressLint("NewApi") // TetheringManager is public from API 36 and present, unchanged, from API 30; supported() checks that.
    private fun turnOn(context: Context, done: (Boolean) -> Unit) {
        hold(context, SWITCH_WAIT_MS + 5_000)
        var told = false
        fun tell(up: Boolean) {
            if (told) return
            told = true
            done(up)
        }
        try {
            val manager = context.getSystemService(TetheringManager::class.java) ?: return tell(false)
            manager.startTethering(
                TetheringManager.TetheringRequest.Builder(TetheringManager.TETHERING_WIFI).build(),
                { handler.post(it) },
                object : TetheringManager.StartTetheringCallback {
                    override fun onTetheringStarted() = tell(true)
                    override fun onTetheringFailed(error: Int) {
                        Log.w(TAG, "Android would not start the hotspot: error $error")
                        tell(false)
                    }
                },
            )
        } catch (e: Exception) {
            Log.w(TAG, "could not start the hotspot: ${e.javaClass.simpleName}")
            return tell(false)
        } catch (e: LinkageError) {
            Log.w(TAG, "no hotspot switch on this Android: ${e.javaClass.simpleName}")
            return tell(false)
        }
        handler.postDelayed({ tell(hotspotOn(context)) }, SWITCH_WAIT_MS)
    }

    /** Asks Android to stop the hotspot and watches it go. The calls are hidden ones, so both are tried. */
    private fun turnOff(context: Context, done: (Boolean) -> Unit) {
        hold(context, SWITCH_WAIT_MS + 5_000)
        if (!hotspotOn(context)) return done(true)
        stopCall(context, "android.net.TetheringManager", context.getSystemService("tethering"))
        val giveUp = SystemClock.elapsedRealtime() + SWITCH_WAIT_MS
        var second = false
        fun check() {
            if (!hotspotOn(context)) return done(true)
            if (SystemClock.elapsedRealtime() >= giveUp) return done(false)
            if (!second && SystemClock.elapsedRealtime() >= giveUp - SWITCH_WAIT_MS / 2) {
                second = true
                stopCall(context, "android.net.ConnectivityManager", context.getSystemService(ConnectivityManager::class.java))
            }
            handler.postDelayed(::check, 1_000)
        }
        handler.postDelayed(::check, 1_000)
    }

    @SuppressLint("PrivateApi", "DiscouragedPrivateApi")
    private fun stopCall(context: Context, type: String, manager: Any?) {
        try {
            Class.forName(type).getMethod("stopTethering", Int::class.javaPrimitiveType).invoke(manager, 0)
        } catch (e: ReflectiveOperationException) {
            Log.w(TAG, "$type would not stop the hotspot: ${e.javaClass.simpleName}")
        } catch (e: RuntimeException) {
            Log.w(TAG, "$type would not stop the hotspot: ${e.javaClass.simpleName}")
        }
    }

    @SuppressLint("PrivateApi", "DiscouragedPrivateApi")
    private fun hotspotOn(context: Context): Boolean = try {
        val wifi = context.getSystemService(WifiManager::class.java)
        WifiManager::class.java.getMethod("isWifiApEnabled").invoke(wifi) == true
    } catch (e: ReflectiveOperationException) {
        false
    } catch (e: RuntimeException) {
        false
    }

    private fun sight(context: Context, wifi: HotspotRules.Wifi): HotspotRules.Sight {
        val battery = context.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
        val level = battery?.getIntExtra(BatteryManager.EXTRA_LEVEL, -1) ?: -1
        val scale = battery?.getIntExtra(BatteryManager.EXTRA_SCALE, -1) ?: -1
        val rx = TrafficStats.getMobileRxBytes()
        val tx = TrafficStats.getMobileTxBytes()
        return HotspotRules.Sight(
            now = System.currentTimeMillis(),
            wifi = wifi,
            hotspotOn = hotspotOn(context),
            wifiRadioOn = context.getSystemService(WifiManager::class.java)?.isWifiEnabled == true,
            batteryPercent = if (level < 0 || scale <= 0) null else level * 100 / scale,
            charging = (battery?.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0) ?: 0) != 0,
            mobileBytes = if (rx < 0 || tx < 0) null else rx + tx,
        )
    }

    /** A sleeping phone still looks when the time comes. */
    private fun schedule(context: Context, at: Long?) {
        val alarms = context.getSystemService(AlarmManager::class.java) ?: return
        val wake = PendingIntent.getBroadcast(
            context, 0, Intent(context, PowerCutReceiver::class.java).setAction(ACTION_LOOK),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        if (at == null) return alarms.cancel(wake)
        val inMs = (at - System.currentTimeMillis()).coerceAtLeast(1_000)
        // A dozing phone holds back alarms closer than nine minutes apart, so short waits are held awake instead.
        if (inMs <= HotspotRules.CHECK_MS) {
            handler.removeCallbacks(lookRunnable)
            handler.postDelayed(lookRunnable, inMs)
            hold(context, inMs + 5_000)
        }
        try {
            alarms.setExactAndAllowWhileIdle(AlarmManager.ELAPSED_REALTIME_WAKEUP, SystemClock.elapsedRealtime() + inMs, wake)
        } catch (e: SecurityException) {
            alarms.setAndAllowWhileIdle(AlarmManager.ELAPSED_REALTIME_WAKEUP, SystemClock.elapsedRealtime() + inMs, wake)
        }
    }

    internal fun alarmed(c: Context) {
        val context = c.applicationContext
        if (!supported()) return
        app = context
        hold(context, SWITCH_WAIT_MS)
        handler.post { if (callback == null) watch(context) else look(context) }
    }

    private fun hold(context: Context, ms: Long) {
        context.getSystemService(PowerManager::class.java)
            ?.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "hq:power-cut")?.acquire(ms)
    }

    private fun notices(context: Context) = context.getSystemService(NotificationManager::class.java)

    private fun note(context: Context, title: Int, body: String, stop: Boolean = false) {
        val manager = notices(context) ?: return
        manager.createNotificationChannel(NotificationChannel(CHANNEL, context.getString(R.string.powercut_channel), NotificationManager.IMPORTANCE_LOW))
        val open = PendingIntent.getActivity(
            context, 0, Intent(context, ShellActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val builder = Notification.Builder(context, CHANNEL).setSmallIcon(HubService.statIcon(context))
            .setContentTitle(context.getString(title)).setContentText(body).setStyle(Notification.BigTextStyle().bigText(body))
            .setContentIntent(open).setLocalOnly(true)
        if (stop) {
            val off = PendingIntent.getBroadcast(
                context, 1, Intent(context, PowerCutReceiver::class.java).setAction(ACTION_STOP),
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
            builder.addAction(Notification.Action.Builder(null, context.getString(R.string.powercut_note_turn_off), off).build())
        }
        manager.notify(NOTE_ID, builder.build())
    }

    /** A home router told apart without its name, which would need the location permission: its IPv4 gateway and DNS. */
    internal fun mark(link: LinkProperties): String? = markOf(
        link.routes.firstOrNull { it.isDefaultRoute && it.gateway is Inet4Address }?.gateway?.hostAddress,
        link.dnsServers.filterIsInstance<Inet4Address>().mapNotNull { it.hostAddress },
    )

    internal fun markOf(gateway: String?, dns: List<String>): String? {
        if (gateway.isNullOrBlank()) return null
        val text = gateway + "|" + dns.sorted().joinToString(",")
        return MessageDigest.getInstance("SHA-256").digest(text.toByteArray()).joinToString("") { "%02x".format(it) }.take(32)
    }

    private fun prefs(c: Context): SharedPreferences = c.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    private fun read(c: Context): HotspotRules.Memory {
        val p = prefs(c)
        fun time(key: String) = p.getLong(key, -1).takeIf { it >= 0 }
        return HotspotRules.Memory(
            atHome = p.getBoolean("atHome", false),
            goneSince = time("goneSince"),
            onlineSince = time("onlineSince"),
            ours = p.getBoolean("ours", false),
            blocked = p.getString("blocked", null)?.let { name -> HotspotRules.Block.entries.firstOrNull { it.name == name } },
            retryAt = p.getLong("retryAt", 0),
            lookUntil = time("lookUntil"),
            lookAt = p.getLong("lookAt", 0),
            startBytes = time("startBytes"),
            heldUntil = time("heldUntil"),
        )
    }

    private fun write(c: Context, m: HotspotRules.Memory) {
        prefs(c).edit()
            .putBoolean("atHome", m.atHome)
            .putLong("goneSince", m.goneSince ?: -1)
            .putLong("onlineSince", m.onlineSince ?: -1)
            .putBoolean("ours", m.ours)
            .putString("blocked", m.blocked?.name)
            .putLong("retryAt", m.retryAt)
            .putLong("lookUntil", m.lookUntil ?: -1)
            .putLong("lookAt", m.lookAt)
            .putLong("startBytes", m.startBytes ?: -1)
            .putLong("heldUntil", m.heldUntil ?: -1)
            .apply()
    }
}

/** The look's alarm and the notice's Turn off button. */
class PowerCutReceiver : BroadcastReceiver() {
    override fun onReceive(c: Context, i: Intent) {
        if (i.action == PowerCutHotspot.ACTION_STOP) PowerCutHotspot.ownerStop(c) else PowerCutHotspot.alarmed(c)
    }
}
