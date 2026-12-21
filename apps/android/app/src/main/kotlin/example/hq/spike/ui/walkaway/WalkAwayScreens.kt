package example.hq.spike.ui.walkaway

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ui.chat.SheetFrame
import example.hq.spike.ui.helpers.OutlineButton
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqKeyboard
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import java.util.Date

/** "2 h 10 min" or "45 min". */
@Composable
private fun left(minutes: Int): String {
    val (h, m) = WalkAwayLogic.hoursAndMinutes(minutes)
    return if (h > 0) stringResource(R.string.walk_away_left_hm, h, m) else stringResource(R.string.walk_away_left_m, m.coerceAtLeast(1))
}

/** The Chat head's button: a clock, green while walking away. It opens the sheet, or, when on, the strip's own buttons are used. */
@Composable
fun WalkAwayButton(ui: WalkAwayUi, onClick: () -> Unit) {
    val on = ui.status.active
    val words = if (on) stringResource(R.string.walk_away_on_label, left(ui.status.minutesLeft)) else stringResource(R.string.walk_away_open)
    IconButton(onClick, Modifier.size(48.dp).testTag("walk-away-button")) {
        Icon(HqIcons.Clock, words, Modifier.size(24.dp), tint = if (on) Mts.BrandGreen else Mts.Ink)
    }
}

/** The line under the bar while walking away: when it ends, +1 h and Stop. Nothing at all while off. */
@Composable
fun WalkAwayStrip(ui: WalkAwayUi, onPlus: () -> Unit, onStop: () -> Unit) {
    if (!ui.status.active) return
    val context = LocalContext.current
    val time = android.text.format.DateFormat.getTimeFormat(context).format(Date(ui.status.endsAtSecs * 1000))
    Row(
        Modifier.fillMaxWidth().background(Mts.Surface100).padding(start = 16.dp, end = 8.dp, top = 4.dp, bottom = 4.dp).testTag("walk-away-strip"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(stringResource(R.string.walk_away_strip, time), style = HqType.BodySm, color = Mts.Ink, modifier = Modifier.weight(1f))
        OutlineButton(stringResource(R.string.walk_away_plus), Modifier.testTag("walk-away-plus"), enabled = !ui.busy, onClick = onPlus)
        OutlineButton(stringResource(R.string.walk_away_stop), Modifier.testTag("walk-away-stop"), enabled = !ui.busy, color = Mts.DangerText, onClick = onStop)
    }
    if (ui.failed) Text(stringResource(R.string.walk_away_failed), style = HqType.BodySm, color = Mts.DangerText, modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp))
}

/** Pick how long, add a note if wanted; each choice starts at once. The floor, as the server lists it, is shown under the choices. */
@Composable
fun WalkAwaySheet(ui: WalkAwayUi, onChoose: (WalkAwayChoice) -> Unit, onNote: (String) -> Unit, onClose: () -> Unit) {
    val title = stringResource(R.string.walk_away_sheet_title)
    SheetFrame(onClose, top = null) {
        Column(
            Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()).padding(start = 16.dp, end = 16.dp, bottom = 16.dp)
                .semantics { paneTitle = title }.testTag("walk-away-sheet"),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Text(title, style = HqType.H2, color = Mts.Ink)
            Text(stringResource(R.string.walk_away_sheet_body), style = HqType.BodySm, color = Mts.InkMuted)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlineButton(stringResource(R.string.walk_away_1h), Modifier.weight(1f).testTag("walk-away-1h"), enabled = !ui.busy) { onChoose(WalkAwayChoice.OneHour) }
                OutlineButton(stringResource(R.string.walk_away_3h), Modifier.weight(1f).testTag("walk-away-3h"), enabled = !ui.busy) { onChoose(WalkAwayChoice.ThreeHours) }
            }
            OutlineButton(stringResource(R.string.walk_away_until_morning), Modifier.fillMaxWidth().testTag("walk-away-morning"), enabled = !ui.busy) { onChoose(WalkAwayChoice.UntilMorning) }
            val shape = RoundedCornerShape(12.dp)
            Box(Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(shape).background(Mts.Surface000).border(1.dp, Mts.Line, shape).padding(horizontal = 16.dp, vertical = 12.dp)) {
                if (ui.note.isEmpty()) Text(stringResource(R.string.walk_away_note_hint), style = HqType.Body, color = Mts.InkMuted)
                BasicTextField(ui.note, { onNote(it.take(NOTE_MAX)) }, Modifier.fillMaxWidth().testTag("walk-away-note"), textStyle = HqType.Body.copy(color = Mts.Ink), cursorBrush = SolidColor(Mts.Ink), keyboardOptions = HqKeyboard.Sentences)
            }
            if (ui.failed) Text(stringResource(R.string.walk_away_failed), style = HqType.BodySm, color = Mts.DangerText)
            if (ui.status.floor.isNotEmpty()) {
                Text(stringResource(R.string.walk_away_floor_title), style = HqType.BodySmBold, color = Mts.Ink)
                ui.status.floor.forEach { line -> Text("\u2022 $line", style = HqType.BodySm, color = Mts.InkMuted) }
            }
        }
    }
}

private const val NOTE_MAX = 200
