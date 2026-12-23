package online.agenthq.home

import android.content.Context
import android.content.Intent
import android.provider.AlarmClock
import android.text.format.DateFormat
import android.util.TypedValue
import android.widget.TextClock
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.res.ResourcesCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import java.util.Date
import kotlinx.coroutines.delay

private const val CLOCK_SP = 44f
private const val DATE_SP = 16f
private val NextSize = 14.sp
private const val MINUTE_MS = 60_000L
private const val NEXT_UP_WINDOW_MS = 3 * 60 * 60 * 1000L

/** The event under way, or the one starting within three hours. All-day entries are not "next". */
internal fun nextUp(events: List<HqCalendarEvent>, nowMs: Long): HqCalendarEvent? =
    events.asSequence()
        .filter { !it.allDay && it.title.isNotBlank() && it.startMs > 0 }
        .filter { it.startMs - nowMs <= NEXT_UP_WINDOW_MS && maxOf(it.endMs, it.startMs) > nowMs }
        .minByOrNull { it.startMs }

/**
 * The time now, moving on each minute while home is on screen and not at all when it is not. What it dates (the next
 * event, how old a note is) would otherwise stand still until HQ had something new to say.
 */
@Composable
internal fun rememberNow(): Long {
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(lifecycle) {
        lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            while (true) {
                now = System.currentTimeMillis()
                delay(MINUTE_MS - now % MINUTE_MS)
            }
        }
    }
    return now
}

/** [atMs] as the phone writes the time of day, with 12 or 24 hours like its clock. */
internal fun Context.timeOfDay(atMs: Long): String = DateFormat.getTimeFormat(this).format(Date(atMs))

/**
 * The time, the date and what is next. Android's own clock view keeps the time, so the launcher runs
 * no timer for it. The time opens alarms and the rest opens the calendar.
 */
@Composable
internal fun HomeHeader(next: HqCalendarEvent?, nowMs: Long) {
    val context = LocalContext.current
    val shape = RoundedCornerShape(Tokens.SmallRadius)
    Row(
        Modifier.fillMaxWidth().padding(top = Tokens.Gap, bottom = Tokens.Gap).testTag("home-header"),
        horizontalArrangement = Arrangement.spacedBy(Tokens.Inset),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.clip(shape).clickable(role = Role.Button) { context.openAlarms() }) {
            Clock(CLOCK_SP, "h:mm", "HH:mm")
        }
        Column(
            Modifier.weight(1f).heightIn(min = Tokens.TouchTarget).clip(shape)
                .clickable(role = Role.Button) { context.openCalendarApp() },
            verticalArrangement = Arrangement.Center,
        ) {
            val date = DateFormat.getBestDateTimePattern(LocalConfiguration.current.locales[0], "EEEEdMMMM")
            Clock(DATE_SP, date, date)
            if (next != null) {
                val time = if (next.startMs <= nowMs) stringResource(R.string.event_now) else context.timeOfDay(next.startMs)
                BasicText(
                    "$time · ${next.title.trim()}",
                    style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Muted, fontSize = NextSize),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
private fun Clock(sizeSp: Float, format12: String, format24: String) {
    AndroidView(factory = { context ->
        TextClock(context).apply {
            format12Hour = format12
            format24Hour = format24
            setTextColor(Tokens.Ink.toArgb())
            setTextSize(TypedValue.COMPLEX_UNIT_SP, sizeSp)
            typeface = ResourcesCompat.getFont(context, R.font.clearsans_bold)
            includeFontPadding = false
        }
    })
}

private fun Context.openAlarms(): Boolean = runCatching {
    startActivity(Intent(AlarmClock.ACTION_SHOW_ALARMS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
}.isSuccess
