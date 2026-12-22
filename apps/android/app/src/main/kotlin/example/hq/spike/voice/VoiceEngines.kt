package example.hq.spike.voice

import android.app.ActivityManager
import android.app.Notification
import android.app.NotificationManager
import android.content.ComponentCallbacks2
import android.content.Context
import android.content.ComponentName
import android.os.Process
import android.os.SystemClock
import android.service.voice.VoiceInteractionService
import example.hq.spike.AlertPoster
import example.hq.spike.HubService
import example.hq.spike.R
import example.hq.spike.download.DlState
import example.hq.spike.download.Downloads
import example.hq.spike.measure.Counter
import example.hq.spike.measure.Counters
import example.hq.spike.ui.shell.Words
import example.hq.spike.update.AppVisibility
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/**
 * One recogniser per process. Loading it takes seconds on a budget phone, so it is loaded ahead of the tap and kept while it is
 * likely to be wanted ([SpeechReady]). The model's download is not here: it is one job on the shared download engine
 * ([Downloads]), which outlives any sheet.
 */
object VoiceEngines {
    const val READY_LINK = "hq://settings/speech"
    private const val READY_NOTICE_ID = 7_960
    @Volatile private var ears: Ears? = null
    @Volatile private var listening = false

    fun ears(context: Context): Ears = ears ?: synchronized(this) {
        ears ?: Ears(context.applicationContext).also { ears = it }
    }

    private const val PREFS = "speech"
    private const val KEEP_KEY = "keep_ready"
    @Volatile private var ready: SpeechReady? = null

    fun keepReady(context: Context): Boolean = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(KEEP_KEY, true)

    fun setKeepReady(context: Context, on: Boolean) {
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putBoolean(KEEP_KEY, on).apply()
        speechReady(context).switched(on)
    }

    fun speechReady(context: Context): SpeechReady = ready ?: synchronized(this) {
        ready ?: build(context.applicationContext).also { ready = it }
    }

    private fun build(app: Context): SpeechReady {
        // Slightly behind the screen's own work, but not in Android's background group: a tap may be waiting for this load.
        val thread = Executors.newSingleThreadScheduledExecutor { work ->
            Thread({
                Process.setThreadPriority(Process.THREAD_PRIORITY_DEFAULT + Process.THREAD_PRIORITY_LESS_FAVORABLE)
                work.run()
            }, "speech-ready")
        }
        return SpeechReady(
            keepOn = { keepReady(app) },
            modelOnPhone = { VoiceModels(app).ready() },
            inFront = { AppVisibility.visible },
            loaded = { ears(app).loaded },
            load = { ears(app).load() },
            unload = { ears(app).unload() },
            phoneShort = { ActivityManager.MemoryInfo().also { app.getSystemService(ActivityManager::class.java)?.getMemoryInfo(it) }.lowMemory },
            letGoForMemory = { Counters.get(app).bump(Counter.SpeechLetGoLowMemory) },
            later = { delayMs, work ->
                val job = thread.schedule(Runnable { work() }, delayMs, TimeUnit.MILLISECONDS)
                val callOff: () -> Unit = { job.cancel(false) }
                callOff
            },
            now = SystemClock::elapsedRealtime,
        )
    }

    /** Whether an [ComponentCallbacks2.onTrimMemory] level means the phone is short, not only that HQ's screen went away. */
    fun memoryShort(level: Int): Boolean =
        level == ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW || level == ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL || level >= ComponentCallbacks2.TRIM_MEMORY_BACKGROUND

    /** True while the speech model is on its way down, for the idle gate before an install. */
    fun downloading(): Boolean = Downloads.states.value[VoiceModels.ITEM_ID] is DlState.Downloading

    /** At the hub's start: once the model is checked, unpack it and say so, whether or not a sheet is open. */
    @Synchronized fun listen(context: Context) {
        if (listening) return
        listening = true
        val app = context.applicationContext
        Downloads.listen { item, s ->
            if (item.id == VoiceModels.ITEM_ID && s is DlState.Done) Thread({ if (VoiceModels(app).finish()) readyNotice(app) }, "speech-unpack").start()
        }
        Thread({ VoiceModels(app).finish() }, "speech-unpack-left").start()
    }

    /** Whether HQ is the phone's assistant: only then is "Hold Home to ask HQ." true. */
    fun isAssistant(context: Context): Boolean = VoiceInteractionService.isActiveService(context, ComponentName(context, AssistantService::class.java))

    private fun readyNotice(c: Context) {
        val w = Words.of(c)
        val b = Notification.Builder(c, AlertPoster.APP_UPDATES).setSmallIcon(HubService.statIcon(c)).setContentTitle(w.s(R.string.speech_ready_notice))
            .setContentIntent(AlertPoster.open(c, READY_LINK)).setAutoCancel(true).setOnlyAlertOnce(true)
        if (isAssistant(c)) b.setContentText(w.s(R.string.speech_ready_notice_body))
        c.getSystemService(NotificationManager::class.java)?.notify(READY_NOTICE_ID, b.build())
    }
}
