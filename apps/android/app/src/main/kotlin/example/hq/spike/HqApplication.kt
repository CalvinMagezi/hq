package example.hq.spike

import android.app.Application
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.Build
import androidx.core.content.ContextCompat
import example.hq.spike.control.PhoneControl
import example.hq.spike.data.FaultReports
import example.hq.spike.data.HqServices
import example.hq.spike.data.StallWatch
import example.hq.spike.safe.CrashMarker
import example.hq.spike.voice.VoiceEngines
import java.io.File

/**
 * Starts the work every launch waits for while Android is still building the first screen. The client, its socket, the sealed token
 * and the few preference files the first screen reads at once are made on a background thread here, so the main thread finds them
 * ready (or waits only for what is left) instead of doing them one after another. It changes nothing a screen can see: a failure
 * here is dropped, and the same call made later on the main thread fails or works exactly as it did before.
 *
 * Only the main process: the safe screen runs in its own process and must not start anything of hq's. Nor after two launches in a row
 * that never drew, which is when the safe screen is what opens.
 */
class HqApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        if (!isMainProcess()) return
        // Before the check below, so a launch that keeps crashing is written down too.
        FaultReports.install(filesDir)
        if (CrashMarker.tripped(filesDir)) return
        val app = this
        PhoneControl.attach(app)
        // A mode HQ set is put back when the owner presses Stop or turns the switch off.
        example.hq.spike.modes.ModeRunner.attach()
        // Rungs 3 and 4 do not outlive the screen. Registered here because Android does not deliver SCREEN_OFF to a manifest receiver.
        ContextCompat.registerReceiver(this, object : BroadcastReceiver() {
            override fun onReceive(context: Context, intent: Intent) = PhoneControl.screenOff(context)
        }, IntentFilter(Intent.ACTION_SCREEN_OFF), ContextCompat.RECEIVER_NOT_EXPORTED)
        Thread({
            // The files the first screen reads on the main thread: each one read from disk the first time, which is slow on a phone with slow storage.
            for (name in EARLY_PREFS) runCatching { app.getSharedPreferences(name, Context.MODE_PRIVATE).all }
            runCatching { HqServices.get(app) }
        }, "hq-warm").start()
        // Release builds only, which are what a phone runs: a test's paused main thread is not a freeze.
        if (!BuildConfig.DEBUG) StallWatch.start(app)
    }

    // A short phone gets the speech model's memory back (about 70 MB); the next tap loads it again.
    @Suppress("DEPRECATION")
    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        if (VoiceEngines.memoryShort(level) && isMainProcess()) VoiceEngines.speechReady(this).memoryLow()
    }

    @Deprecated("Deprecated in Java")
    override fun onLowMemory() {
        super.onLowMemory()
        if (isMainProcess()) VoiceEngines.speechReady(this).memoryLow()
    }

    private fun isMainProcess(): Boolean {
        val name = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) Application.getProcessName() else runCatching { File("/proc/self/cmdline").readText().trim('\u0000') }.getOrNull()
        return name == packageName
    }

    private companion object {
        val EARLY_PREFS = listOf("startup", "firstrun", "notif_access", "app_lock", "hub", "web_assets", "internal", "secrets")
    }
}
