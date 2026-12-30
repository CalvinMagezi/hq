package example.hq.spike.capture

import android.app.AlarmManager
import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.net.Uri
import android.os.SystemClock
import android.text.SpannableStringBuilder
import android.text.Spanned
import android.text.style.ForegroundColorSpan
import android.text.style.StyleSpan
import android.util.TypedValue
import android.view.View
import android.widget.RemoteViews
import example.hq.spike.AlertPoster
import example.hq.spike.LinkActivity
import example.hq.spike.R
import example.hq.spike.bridge.BridgeSupervisor
import example.hq.spike.data.HqServices
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.notifications
import example.hq.spike.home.HqStateFeed
import example.hq.spike.ui.inbox.InboxSections
import example.hq.spike.ui.inbox.InboxWords
import java.time.LocalTime
import kotlinx.coroutines.runBlocking
import org.json.JSONObject
import example.hq.spike.data.inProgress

/** The three home screen widgets, drawn from what HQ last said. They never fetch on their own: the hub's poll pushes into them. */
class CaptureWidget : AppWidgetProvider() {
    override fun onUpdate(c: Context, m: AppWidgetManager, ids: IntArray) = Widgets.renderAll(c)
}

/** One tap opens the voice sheet, the same one holding Home opens. */
class AskWidget : AppWidgetProvider() {
    override fun onUpdate(c: Context, m: AppWidgetManager, ids: IntArray) = Widgets.renderAll(c)
}

class NeedsYouWidget : AppWidgetProvider() {
    override fun onUpdate(c: Context, m: AppWidgetManager, ids: IntArray) = Widgets.renderAll(c)
    /** Made smaller or larger: the words are set to what has room. */
    override fun onAppWidgetOptionsChanged(c: Context, m: AppWidgetManager, id: Int, options: android.os.Bundle) = Widgets.renderAll(c)
}

class TasksWidget : AppWidgetProvider() {
    override fun onUpdate(c: Context, m: AppWidgetManager, ids: IntArray) = Widgets.renderAll(c)
    /** Made taller or shorter: draw as many tasks as fit now. */
    override fun onAppWidgetOptionsChanged(c: Context, m: AppWidgetManager, id: Int, options: android.os.Bundle) = Widgets.renderAll(c)
}

/** What the Needs you widget says: a count, or that it is quiet and when that was last checked. */
data class NeedsFacts(val count: Int, val title: String?, val checkedAt: String, val checkedMs: Long = 0L)

/**
 * What one poll's answer asks of the Needs you widget. The hub polls every 20 seconds, and a launcher redraws a widget each time it
 * is handed a new picture, so an answer that says what the widget already says is not saved or drawn again, only now and then:
 * the saved time stays fresh enough that the widget never reads as stale, and a quiet widget's "Checked" minute moves on.
 */
object NeedsStamp {
    /** How old the saved time may get while nothing changes; well under the 10 minutes after which the widget says "Last checked". */
    const val SAVE_EVERY_MS = 2 * 60_000L
    /** Mirrors the widget's own stale line (see [Widgets]); an answer after this long redraws the widget so the line goes away. */
    const val STALE_MS = 10 * 60 * 1000L

    data class Step(val persist: Boolean, val render: Boolean)

    fun decide(old: NeedsFacts, count: Int, title: String?, nowMs: Long, clock: String): Step {
        val changed = old.count != count || old.title != title
        val wasStale = old.checkedMs == 0L || nowMs - old.checkedMs > STALE_MS
        // A quiet widget prints "Checked HH:mm", so it is drawn again when the minute moves; one with items prints no time.
        val minuteMoved = count == 0 && old.checkedAt != clock
        val render = changed || wasStale || minuteMoved
        return Step(persist = render || nowMs - old.checkedMs >= SAVE_EVERY_MS, render = render)
    }
}

/** One row of the Tasks widget: the task's id for opening it, its number and its title. */
data class TaskLine(val id: String, val number: String, val title: String)

object Widgets {
    private const val FILE = "widgets"
    private const val COUNT = "needs_count"
    private const val TITLE = "needs_title"
    private const val CHECKED = "checked"
    private const val CHECKED_MS = "checked_ms"
    /** How old the last answer from HQ may be before the widget says when it was read. */
    private const val STALE_MS = NeedsStamp.STALE_MS
    /** The most items one poll reads, so a count at this size means "at least". */
    private const val NEEDS_CAP = 30
    /** Under this width or height the Needs you widget uses its short words. */
    private const val NEEDS_ROOMY_DP = 150
    private const val LARGE_TEXT = 1.15f
    private const val TASKS = "tasks"
    private const val TASKS_TOTAL = "tasks_total"
    private const val TASKS_EVERY_MS = 60_000L
    private const val FOLLOWED_NEEDS_EVERY_MS = 20_000L
    /** Whose facts are kept: the followed device's id, or blank for this device's own HQ. */
    private const val SOURCE = "hq"
    private const val MAX_ROWS = 3
    /** The Tasks widget's edge space and its top line, in widget_tasks.xml. */
    private const val TASKS_FRAME_DP = 72
    /** One task on one line of 14 sp text. */
    private const val TASK_ROW_DP = 22

    @Volatile private var tasksAt = 0L
    @Volatile private var followedNeedsAt = 0L

    private fun prefs(c: Context) = c.getSharedPreferences(FILE, Context.MODE_PRIVATE)

    /** The last thing HQ said about what needs the owner, kept so the widget has something to show while HQ is still starting. */
    fun needsFacts(c: Context): NeedsFacts = prefs(c).let { NeedsFacts(it.getInt(COUNT, 0), it.getString(TITLE, null), it.getString(CHECKED, "") ?: "", it.getLong(CHECKED_MS, 0L)) }

    /** The facts of one HQ are dropped when the widgets turn to another, so neither is ever shown as the other's. */
    private fun turnTo(c: Context, followed: String) {
        if (prefs(c).getString(SOURCE, "") == followed) return
        prefs(c).edit().clear().putString(SOURCE, followed).apply()
        tasksAt = 0L
        followedNeedsAt = 0L
        renderAll(c)
    }

    /** Called by the hub's poll of this device's own HQ, with how many items wait and the newest one's title. */
    @JvmStatic
    fun needs(c: Context, count: Int, newestTitle: String?) {
        // While another HQ is shown here, this one's count would answer for it.
        if (BridgeSupervisor.followTarget(c) != null) return
        turnTo(c, "")
        keep(c, count, newestTitle)
    }

    /** Called by the hub's poll: while this device shows another's HQ, what needs the owner is read from that one. */
    @JvmStatic
    fun followedNeeds(c: Context) {
        val followed = BridgeSupervisor.followTarget(c) ?: return
        turnTo(c, followed)
        val now = SystemClock.elapsedRealtime()
        if (now - followedNeedsAt < FOLLOWED_NEEDS_EVERY_MS || !present(c, NeedsYouWidget::class.java)) return
        val client = HqStateFeed.followedClient() ?: return
        followedNeedsAt = now
        val items = try { runBlocking { client.notifications("pending", NEEDS_CAP).items } } catch (e: HqUnavailable) { return }
        // Counted as HQ Home counts it, so the launcher and the widget on one screen agree.
        val waiting = items.filter { !it.silenced && InboxSections.asks(InboxWords.card(it)) }
        keep(c, waiting.size, waiting.firstOrNull()?.title?.ifBlank { null })
    }

    private fun keep(c: Context, count: Int, newestTitle: String?) {
        val now = System.currentTimeMillis()
        val clock = example.hq.spike.ui.shell.PhoneClock.also { it.read(c) }.time(LocalTime.now())
        val step = NeedsStamp.decide(needsFacts(c), count, newestTitle, now, clock)
        if (step.persist) prefs(c).edit().putInt(COUNT, count).putString(TITLE, newestTitle).putString(CHECKED, clock).putLong(CHECKED_MS, now).apply()
        if (step.render) renderAll(c)
        if (step.persist) lookAgainWhenStale(c)
    }

    /**
     * Draws the widget once more when what it says turns old, so it does not go on saying "nothing" long after HQ stopped answering.
     * Every answer from HQ pushes this back. The alarm never wakes the phone: it runs when the phone is next in use.
     */
    private fun lookAgainWhenStale(c: Context) {
        val ids = AppWidgetManager.getInstance(c).getAppWidgetIds(ComponentName(c, NeedsYouWidget::class.java))
        if (ids.isEmpty()) return
        val again = Intent(c, NeedsYouWidget::class.java).setAction(AppWidgetManager.ACTION_APPWIDGET_UPDATE).putExtra(AppWidgetManager.EXTRA_APPWIDGET_IDS, ids)
        val pending = PendingIntent.getBroadcast(c, 0, again, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        c.getSystemService(AlarmManager::class.java)?.set(AlarmManager.ELAPSED_REALTIME, SystemClock.elapsedRealtime() + STALE_MS + NeedsStamp.SAVE_EVERY_MS, pending)
    }

    /** Called by the hub's poll: reads the tasks in progress at most once a minute, and only when such a widget is on a screen. */
    @JvmStatic
    fun refreshTasks(c: Context) {
        val followed = BridgeSupervisor.followTarget(c)
        turnTo(c, followed.orEmpty())
        val now = SystemClock.elapsedRealtime()
        if (now - tasksAt < TASKS_EVERY_MS || !present(c, TasksWidget::class.java)) return
        val client = (if (followed == null) HqServices.get(c.applicationContext).background else HqStateFeed.followedClient()) ?: return
        tasksAt = now
        // HQ may be starting or down: the widget keeps what it last showed.
        val rows = try { runBlocking { client.inProgress(MAX_ROWS) } } catch (e: HqUnavailable) { return }
        prefs(c).edit().putString(TASKS, rows.first.joinToString("\n") { "${it.id}\t${it.number}\t${it.title.replace('\n', ' ')}" }).putInt(TASKS_TOTAL, rows.second).apply()
        renderAll(c)
    }

    fun taskLines(c: Context): Pair<List<TaskLine>, Int> {
        val p = prefs(c)
        val lines = p.getString(TASKS, "").orEmpty().lines().filter { it.isNotBlank() }.mapNotNull { l -> l.split('\t', limit = 3).takeIf { it.size == 3 }?.let { TaskLine(it[0], it[1], it[2]) } }
        return lines to p.getInt(TASKS_TOTAL, lines.size)
    }

    fun present(c: Context, kind: Class<*>): Boolean = AppWidgetManager.getInstance(c).getAppWidgetIds(ComponentName(c, kind)).isNotEmpty()

    fun renderAll(c: Context) {
        val m = AppWidgetManager.getInstance(c)
        for (id in m.getAppWidgetIds(ComponentName(c, CaptureWidget::class.java))) m.updateAppWidget(id, capture(c))
        for (id in m.getAppWidgetIds(ComponentName(c, AskWidget::class.java))) m.updateAppWidget(id, ask(c))
        for (id in m.getAppWidgetIds(ComponentName(c, NeedsYouWidget::class.java))) {
            // In portrait, where these sit, a widget is as narrow as its least width and as tall as its greatest height.
            val size = m.getAppWidgetOptions(id)
            m.updateAppWidget(id, needsView(c, size.getInt(AppWidgetManager.OPTION_APPWIDGET_MIN_WIDTH), size.getInt(AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT)))
        }
        for (id in m.getAppWidgetIds(ComponentName(c, TasksWidget::class.java))) m.updateAppWidget(id, tasksView(c, m.getAppWidgetOptions(id).getInt(AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT)))
    }

    private fun captureIntent(c: Context, code: Int, mode: CaptureMode?): PendingIntent {
        val i = Intent(c, CaptureActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        mode?.let { i.putExtra(CaptureActivity.EXTRA_MODE, it.name.lowercase()) }
        return PendingIntent.getActivity(c, code, i, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    }

    private fun capture(c: Context) = RemoteViews(c.packageName, R.layout.widget_capture).apply {
        // Anywhere on the widget that is not a button opens a note: a tap that lands between the buttons is not lost.
        setOnClickPendingIntent(R.id.capture_root, captureIntent(c, 1, CaptureMode.Note))
        setOnClickPendingIntent(R.id.capture_field, captureIntent(c, 1, CaptureMode.Note))
        setOnClickPendingIntent(R.id.capture_text, captureIntent(c, 1, CaptureMode.Note))
        setOnClickPendingIntent(R.id.capture_note, captureIntent(c, 2, CaptureMode.Note))
        setOnClickPendingIntent(R.id.capture_task, captureIntent(c, 3, CaptureMode.Task))
    }

    private fun ask(c: Context) = RemoteViews(c.packageName, R.layout.widget_ask).apply {
        val open = PendingIntent.getActivity(c, 5, example.hq.spike.voice.VoiceActivity.intent(c).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        setOnClickPendingIntent(R.id.ask_root, open)
        setOnClickPendingIntent(R.id.ask_mic, open)
        setOnClickPendingIntent(R.id.ask_text, open)
    }

    /** Whether a Needs you widget this size has no room for the usual words. 0 is a launcher that does not say. */
    fun needsIsSmall(widthDp: Int, heightDp: Int, fontScale: Float): Boolean =
        (widthDp in 1 until NEEDS_ROOMY_DP) || (heightDp > 0 && heightDp < NEEDS_ROOMY_DP * fontScale)

    fun needsView(c: Context, widthDp: Int = 0, heightDp: Int = 0): RemoteViews {
        val f = needsFacts(c)
        val showTitles = CapturePrefs.showTitles(c)
        val fontScale = c.resources.configuration.fontScale
        val small = needsIsSmall(widthDp, heightDp, fontScale)
        return RemoteViews(c.packageName, R.layout.widget_needs).apply {
            setOnClickPendingIntent(R.id.needs_root, shown(c, "hq://inbox"))
            val stale = f.checkedMs != 0L && System.currentTimeMillis() - f.checkedMs > STALE_MS
            val footer = if (stale && f.checkedAt.isNotBlank()) "${if (small) "As of" else "Last checked"} ${f.checkedAt}" else ""
            val pad = ((if (small) 8 else 16) * c.resources.displayMetrics.density).toInt()
            setViewPadding(R.id.needs_root, pad, pad, pad, pad)
            setInt(R.id.needs_hint, "setMaxLines", if (small) 1 else 2)
            // With large text in a small widget the count and the label are all that fit.
            val noRoomForHint = small && fontScale > LARGE_TEXT && f.count > 0
            setViewVisibility(R.id.needs_hint, if (noRoomForHint) View.GONE else View.VISIBLE)
            setTextViewTextSize(R.id.needs_count, TypedValue.COMPLEX_UNIT_SP, if (small) 28f else 44f)
            when {
                f.checkedMs == 0L -> {
                    setTextViewText(R.id.needs_label, "HQ")
                    setViewVisibility(R.id.needs_count, View.GONE)
                    setTextViewText(R.id.needs_hint, if (small) "Waiting" else "Waiting for HQ")
                    setTextViewText(R.id.needs_footer, "")
                }
                f.count > 0 -> {
                    setTextViewText(R.id.needs_label, "NEEDS YOU")
                    setViewVisibility(R.id.needs_count, View.VISIBLE)
                    setTextViewText(R.id.needs_count, if (f.count >= NEEDS_CAP) "$NEEDS_CAP+" else f.count.toString())
                    setTextViewText(R.id.needs_hint, if (showTitles && !f.title.isNullOrBlank()) f.title else "Tap to review")
                    setTextViewText(R.id.needs_footer, footer)
                }
                else -> {
                    setTextViewText(R.id.needs_label, "QUIET")
                    setViewVisibility(R.id.needs_count, View.GONE)
                    // Old news is told as old: HQ may have stopped, and something may have come since.
                    setTextViewText(R.id.needs_hint, when {
                        small && stale -> "No news"
                        small -> "All clear"
                        stale -> "Nothing needed you when HQ last answered."
                        else -> "Nothing needs you right now."
                    })
                    setTextViewText(R.id.needs_footer, if (f.checkedAt.isBlank()) "" else if (stale) footer else "Checked ${f.checkedAt}")
                }
            }
        }
    }

    /** How many task rows a widget [heightDp] tall has room for, one to three; 0 is a launcher that does not say, and gets all three. */
    fun rowsThatFit(heightDp: Int, fontScale: Float): Int =
        if (heightDp <= 0) MAX_ROWS else ((heightDp - TASKS_FRAME_DP) / (TASK_ROW_DP * fontScale)).toInt().coerceIn(1, MAX_ROWS)

    fun tasksView(c: Context, heightDp: Int = 0): RemoteViews {
        val (all, total) = taskLines(c)
        val fit = rowsThatFit(heightDp, c.resources.configuration.fontScale)
        val lines = all.take(fit)
        val rows = intArrayOf(R.id.task_row1, R.id.task_row2, R.id.task_row3)
        // Before HQ has answered once the widget knows nothing: it must not say that nothing is in progress.
        val heard = prefs(c).contains(TASKS)
        return RemoteViews(c.packageName, R.layout.widget_tasks).apply {
            setOnClickPendingIntent(R.id.tasks_root, shown(c, "hq://tasks"))
            setTextViewText(R.id.tasks_label, if (heard) "IN PROGRESS · $total" else "IN PROGRESS")
            setTextViewText(R.id.tasks_empty, if (heard) "Nothing in progress." else "Waiting for HQ")
            setOnClickPendingIntent(R.id.tasks_add, captureIntent(c, 4, CaptureMode.Task))
            setViewVisibility(R.id.tasks_empty, if (lines.isEmpty()) View.VISIBLE else View.GONE)
            rows.forEachIndexed { i, rowId ->
                val line = lines.getOrNull(i)
                // The rows that fit share the height, so none is cut off below the edge. One with no task keeps its place, so the others stay
                // at the top; with no tasks at all the rows make way for the line that says so.
                setViewVisibility(rowId, if (line != null) View.VISIBLE else if (lines.isEmpty() || i >= fit) View.GONE else View.INVISIBLE)
                if (line != null) {
                    setTextViewText(rowId, numbered(line))
                    setOnClickPendingIntent(rowId, shown(c, "hq://tasks/${line.id}"))
                }
            }
        }
    }

    /** A widget's tap comes from outside the app, so while it shows another HQ the tap lands there. */
    private fun shown(c: Context, link: String): PendingIntent =
        PendingIntent.getActivity(c, link.hashCode(), Intent(c, LinkActivity::class.java).setAction(Intent.ACTION_VIEW).setData(Uri.parse(link)), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)

    /** "061 Workstream C": the number in white and bold, then the title. */
    private fun numbered(line: TaskLine): CharSequence = SpannableStringBuilder().apply {
        append(line.number)
        setSpan(StyleSpan(android.graphics.Typeface.BOLD), 0, length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
        setSpan(ForegroundColorSpan(Color.WHITE), 0, length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
        append(' ').append(line.title)
    }

    /** The number is the last part of the display id ("PERSONAL-INBOX-061" is "061"). */
    fun numberOf(displayId: String): String = displayId.substringAfterLast('-').ifBlank { displayId }

    /** Asks Android to put a widget on the home screen; false when the launcher cannot. */
    fun pin(c: Context, kind: Class<*>): Boolean {
        val m = AppWidgetManager.getInstance(c)
        return m.isRequestPinAppWidgetSupported && m.requestPinAppWidget(ComponentName(c, kind), null, null)
    }

    fun json(o: JSONObject): String = o.toString()
}
