package example.hq.spike.bridge

import android.app.ActivityManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.os.BatteryManager
import android.os.Build
import android.os.PowerManager
import android.util.Log
import example.hq.spike.Bell
import java.io.File
import java.util.concurrent.atomic.AtomicBoolean
import java.util.function.BooleanSupplier

/**
 * Keeps `hqhome/device-facts.json` current: the readings only Android's own APIs can give (battery health, charge source, power
 * saver, heat, network kind, free memory), for the hub to join to what it reads itself (`docs/plans/host-state-tools.md`, slice
 * S2). The rules for what is written live in [DeviceFactsRules] and are tested there.
 *
 * It writes when the battery or power saver changes (at most every 30 seconds), at least every 5 minutes, and at once when the hub
 * drops `device-facts.want` beside it (a `fresh` ask). Started from `HubService` like the other watchers and ends when the hub
 * generation changes. Nothing leaves the phone from here: the file is read by the hub on the same phone.
 */
object DeviceFactsWatch {
    private const val TAG = "DeviceFactsWatch"
    private val bell = Bell()

    /** The service is ending: the loop looks at once and ends. */
    @JvmStatic fun wake() = bell.ring()

    @JvmStatic
    fun watch(context: Context, alive: BooleanSupplier) {
        val dir = File(context.filesDir, "hqhome").apply { mkdirs() }
        val file = File(dir, DeviceFactsRules.FILE)
        val want = File(dir, DeviceFactsRules.WANT)
        val dirty = AtomicBoolean(true)
        val receiver = object : BroadcastReceiver() {
            override fun onReceive(c: Context, intent: Intent) { if (!dirty.getAndSet(true)) bell.ring() }
        }
        val filter = IntentFilter().apply {
            addAction(Intent.ACTION_BATTERY_CHANGED)
            addAction(PowerManager.ACTION_POWER_SAVE_MODE_CHANGED)
        }
        val registered = runCatching { context.registerReceiver(receiver, filter) }.isSuccess
        val asks = HubAsk(dir, DeviceFactsRules.WANT, bell).apply { startWatching() }
        var lastWrite = 0L
        var data: DeviceFactsRules.DataUse? = null
        var seenWant = want.lastModified()
        try {
            while (alive.getAsBoolean()) {
                val now = System.currentTimeMillis()
                val stamp = want.lastModified()
                val asked = stamp != seenWant
                var wait = DeviceFactsRules.waitMs(lastWrite, now, asked, dirty.get())
                if (wait == 0L) {
                    seenWant = stamp
                    dirty.set(false)
                    if (data == null || asked || now - data.atSecs * 1000 >= DeviceFactsRules.DATA_EVERY_MS) {
                        data = DeviceDataUse.read(context, now)
                    }
                    if (write(context, file, data)) lastWrite = now
                    wait = DeviceFactsRules.MIN_GAP_MS
                }
                try { bell.await(minOf(wait, HubAsk.LOOK_MS)) } catch (_: InterruptedException) { return }
            }
        } finally {
            asks.stopWatching()
            if (registered) runCatching { context.unregisterReceiver(receiver) }
        }
    }

    private fun write(context: Context, file: File, data: DeviceFactsRules.DataUse?): Boolean {
        val body = DeviceFactsRules.report(read(context).copy(data = data))
        // Written beside it and moved in, so the hub never reads half a report.
        return runCatching {
            val part = File(file.path + ".part")
            part.writeText(body)
            if (!part.renameTo(file)) { part.delete(); false } else true
        }.getOrElse {
            Log.w(TAG, "could not write the device facts: ${it.javaClass.simpleName}")
            false
        }
    }

    private fun read(context: Context): DeviceFactsRules.Reading {
        val battery = runCatching { context.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED)) }.getOrNull()
        val pm = context.getSystemService(Context.POWER_SERVICE) as? PowerManager
        val power = battery?.let {
            val status = it.getIntExtra(BatteryManager.EXTRA_STATUS, -1)
            val plugged = it.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0)
            DeviceFactsRules.Power(
                percent = DeviceFactsRules.percent(it.getIntExtra(BatteryManager.EXTRA_LEVEL, -1), it.getIntExtra(BatteryManager.EXTRA_SCALE, -1)),
                charging = PowerWatcher.charging(status, plugged),
                health = DeviceFactsRules.health(it.getIntExtra(BatteryManager.EXTRA_HEALTH, -1)),
                chargeType = DeviceFactsRules.chargeType(plugged),
                tempCelsius = DeviceFactsRules.tempCelsius(it.getIntExtra(BatteryManager.EXTRA_TEMPERATURE, Int.MIN_VALUE)),
                saver = pm?.isPowerSaveMode,
            )
        }
        val thermal = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            pm?.let { DeviceFactsRules.throttled(runCatching { it.currentThermalStatus }.getOrDefault(-1)) }
        } else null
        return DeviceFactsRules.Reading(
            atSecs = System.currentTimeMillis() / 1000,
            power = power,
            throttled = thermal,
            net = network(context),
            memoryFreePercent = memory(context),
        )
    }

    private fun network(context: Context): DeviceFactsRules.Net? = runCatching {
        val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager
        val caps = cm.getNetworkCapabilities(cm.activeNetwork) ?: return@runCatching DeviceFactsRules.network(false, false, false, null)
        DeviceFactsRules.network(
            wifi = caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI),
            cellular = caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR),
            ethernet = caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET),
            notMetered = caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED),
        )
    }.getOrNull()

    private fun memory(context: Context): Double? = runCatching {
        val am = context.getSystemService(Context.ACTIVITY_SERVICE) as ActivityManager
        val info = ActivityManager.MemoryInfo().also { am.getMemoryInfo(it) }
        DeviceFactsRules.memoryFreePercent(info.availMem, info.totalMem)
    }.getOrNull()
}
