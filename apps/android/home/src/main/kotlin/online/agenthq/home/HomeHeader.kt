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
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.res.ResourcesCompat
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter

private const val CLOCK_SP = 44f
private const val DATE_SP = 16f
private val NextSize = 14.sp
private const val NEXT_UP_WINDOW_MS = 3 * 60 * 60 * 1000L

/** The event under way, or the one starting within three hours. All-day entries are not "next". */
internal fun nextUp(events: List<HqCalendarEvent>, nowMs: Long): HqCalendarEvent? =
    events.asSequence()
        .filter { !it.allDay && it.title.isNotBlank() && it.startMs > 0 }
        .filter { it.startMs - nowMs <= NEXT_UP_WINDOW_MS && maxOf(it.endMs, it.startMs) > nowMs }
        .minByOrNull { it.startMs }

/**
 * The time, the date and what is next. Android's own clock view keeps the time, so the launcher runs
 * no timer for it. The time opens alarms and the rest opens the calendar.
 */
@Composable
internal fun HomeHeader(next: HqCalendarEvent?, nowMs: Long) {
    val context = LocalContext.current
    Row(
        Modifier.fillMaxWidth().padding(top = Tokens.Gap, bottom = Tokens.Gap).testTag("home-header"),
        horizontalArrangement = Arrangement.spacedBy(Tokens.Inset),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.clickable(role = Role.Button) { context.openAlarms() }) {
            Clock(CLOCK_SP, "h:mm", "HH:mm")
        }
        Column(
            Modifier.weight(1f).heightIn(min = Tokens.TouchTarget)
                .clickable(role = Role.Button) { context.openCalendarApp() },
            verticalArrangement = Arrangement.Center,
        ) {
            val date = DateFormat.getBestDateTimePattern(LocalConfiguration.current.locales[0], "EEEEdMMMM")
            Clock(DATE_SP, date, date)
            if (next != null) {
                val time = Instant.ofEpochMilli(next.startMs).atZone(ZoneId.systemDefault())
                    .format(DateTimeFormatter.ofPattern("HH:mm"))
                val text = if (next.startMs <= nowMs) "Now · ${next.title.trim()}" else "$time · ${next.title.trim()}"
                BasicText(
                    text,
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
