package example.hq.spike.modes

import android.Manifest
import android.app.NotificationManager
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioManager
import example.hq.spike.calendar.AndroidCalendarReader
import example.hq.spike.calendar.CalendarStoreException
import example.hq.spike.control.ControlCore
import example.hq.spike.control.ControlListener
import example.hq.spike.control.PhoneControl
import example.hq.spike.control.Rung
import example.hq.spike.home.HqStateStore
import java.io.File
import java.time.ZoneId

/** The phone's Do Not Disturb, ringer and media volume. Needs the owner's Do Not Disturb access, granted in Android's own settings. */
class AndroidSystemModes(context: Context) : SystemModes {
    private val app = context.applicationContext
    private val nm = app.getSystemService(NotificationManager::class.java)
    private val audio = app.getSystemService(AudioManager::class.java)

    override fun hasAccess(): Boolean = nm?.isNotificationPolicyAccessGranted == true

    override fun read(): Levels = Levels(
        dnd = when (nm?.currentInterruptionFilter) {
            NotificationManager.INTERRUPTION_FILTER_PRIORITY -> Dnd.Priority
            NotificationManager.INTERRUPTION_FILTER_ALARMS -> Dnd.Alarms
            NotificationManager.INTERRUPTION_FILTER_NONE -> Dnd.Silence
            else -> Dnd.Off
        },
        ringer = when (audio?.ringerMode) {
            AudioManager.RINGER_MODE_SILENT -> Ringer.Silent
            AudioManager.RINGER_MODE_VIBRATE -> Ringer.Vibrate
            else -> Ringer.Normal
        },
        media = audio?.getStreamVolume(AudioManager.STREAM_MUSIC) ?: 0,
    )

    override fun mediaMax(): Int = audio?.getStreamMaxVolume(AudioManager.STREAM_MUSIC) ?: 0

    override fun write(w: Writes) {
        // Do Not Disturb first: with it on, Android decides which ringer changes still take effect.
        w.dnd?.let {
            nm?.setInterruptionFilter(
                when (it) {
                    Dnd.Off -> NotificationManager.INTERRUPTION_FILTER_ALL
                    Dnd.Priority -> NotificationManager.INTERRUPTION_FILTER_PRIORITY
                    Dnd.Alarms -> NotificationManager.INTERRUPTION_FILTER_ALARMS
                    Dnd.Silence -> NotificationManager.INTERRUPTION_FILTER_NONE
                },
            )
        }
        w.ringer?.let {
            audio?.ringerMode = when (it) {
                Ringer.Normal -> AudioManager.RINGER_MODE_NORMAL
                Ringer.Vibrate -> AudioManager.RINGER_MODE_VIBRATE
                Ringer.Silent -> AudioManager.RINGER_MODE_SILENT
            }
        }
        w.media?.let { audio?.setStreamVolume(AudioManager.STREAM_MUSIC, it, 0) }
    }
}

/** The mode and the owner's choices, in two small private files written the same way as the control state. */
class ModeFilesOnDisk(context: Context) : ModeFiles {
    private val dir = context.applicationContext.filesDir

    override fun state(): ModeState = read(STATE)?.let(ModeWire::stateFromJson) ?: ModeState()

    override fun save(s: ModeState) = write(STATE, ModeWire.stateToJson(s))

    override fun config(): ModeConfig = read(CONFIG)?.let(ModeWire::configFromJson) ?: ModeConfig()

    fun saveConfig(c: ModeConfig) = write(CONFIG, ModeWire.configToJson(c))

    private fun read(name: String): String? = File(dir, name).takeIf { it.isFile }?.readText()

    private fun write(name: String, text: String) {
        val tmp = File(dir, "$name.tmp")
        tmp.writeText(text)
        check(tmp.renameTo(File(dir, name))) { "could not save $name" }
    }

    private companion object {
        const val STATE = "mode-state.json"
        const val CONFIG = "mode-config.json"
    }
}

/**
 * The one place the rest of the app talks to modes. [tick] runs from the hub poll, so a calendar meeting or the night hours start
 * and end a mode with no screen open. Stop and the owner's switch turning off put everything back.
 */
object ModeRunner : ControlListener {
    @Volatile private var controller: ModeController? = null

    private fun controller(c: Context): ModeController = controller ?: synchronized(this) {
        controller ?: ModeController(ModeFilesOnDisk(c), AndroidSystemModes(c), PhoneControl).also { controller = it }
    }

    /** Called once from the application. */
    fun attach() {
        PhoneControl.listen(this)
    }

    fun state(c: Context): ModeState = ModeFilesOnDisk(c).state()
    fun config(c: Context): ModeConfig = ModeFilesOnDisk(c).config()
    fun hasAccess(c: Context): Boolean = AndroidSystemModes(c).hasAccess()

    fun saveConfig(c: Context, config: ModeConfig) {
        ModeFilesOnDisk(c).saveConfig(config)
        tick(c)
    }

    /** Runs the owner's pick. Call off the main thread. */
    fun choose(c: Context, mode: Mode): SetResult {
        val app = c.applicationContext
        val r = controller(app).choose(mode, live(app))
        publish(app)
        return r
    }

    /** One look at the calendar and the clock. Cheap when nothing is switched on. Call off the main thread. */
    @JvmStatic
    fun tick(c: Context) {
        val app = c.applicationContext
        PhoneControl.attach(app)
        val switchOn = ControlCore.allows(PhoneControl.state(), Rung.Switches, System.currentTimeMillis())
        val files = ModeFilesOnDisk(app)
        if (!switchOn && files.state().mode == Mode.Normal) return
        controller(app).tick(switchOn, files.config(), { slots(app) }, ZoneId.systemDefault())
        publish(app)
    }

    /** Whether [tick] has anything to do on the clock: the Switches rung is on, or a mode is active. The alert loop waits long when it has not. */
    @JvmStatic
    fun needsClock(c: Context): Boolean {
        val app = c.applicationContext
        PhoneControl.attach(app)
        val switchOn = ControlCore.allows(PhoneControl.state(), Rung.Switches, System.currentTimeMillis())
        return switchOn || ModeFilesOnDisk(app).state().mode != Mode.Normal
    }

    override fun onStop(c: Context) {
        val app = c.applicationContext
        controller(app).release(live(app))
        publish(app)
    }

    override fun onRungOff(c: Context, rung: Rung) {
        if (rung != Rung.Switches) return
        val app = c.applicationContext
        controller(app).release()
        publish(app)
    }

    /** The mode goes into the state the launcher reads: its name, nothing else. */
    private fun publish(c: Context) {
        val id = ModeFilesOnDisk(c).state().mode.id
        HqStateStore.update(c) { it.copy(control = it.control.copy(mode = id)) }
    }

    /** The trigger windows that are on now, so Stop keeps them from starting again. Best effort: no calendar means none. */
    private fun live(c: Context): List<Candidate> {
        val files = ModeFilesOnDisk(c)
        return ModeTriggers.all(files.config(), slots(c), System.currentTimeMillis(), ZoneId.systemDefault())
    }

    /** Meetings happening now, cut down to ids and times. Nothing about them is kept. */
    private fun slots(c: Context): List<Slot> {
        if (!ModeFilesOnDisk(c).config().calendar) return emptyList()
        if (c.checkSelfPermission(Manifest.permission.READ_CALENDAR) != PackageManager.PERMISSION_GRANTED) return emptyList()
        val now = System.currentTimeMillis()
        return try {
            AndroidCalendarReader(c).instances(now, now + 1).map { Slot(it.eventId, it.beginMs, it.endMs, it.allDay) }
        } catch (e: CalendarStoreException) {
            emptyList()
        }
    }
}
