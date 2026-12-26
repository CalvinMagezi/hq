package example.hq.spike.ui.screenwatch

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ui.helpers.OutlineButton
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/** Over whatever is on screen while HQ or an agent uses one: the live picture, what it is doing, Stop and Take over. */
@Composable
fun ScreenWatchStrip(ui: ScreenWatchUi, onToggle: () -> Unit, onStop: () -> Unit, onTakeOver: () -> Unit) {
    val seen = ui.seen ?: return
    val name = when (seen.host) {
        ScreenWatchLogic.HERE -> stringResource(R.string.screen_here)
        else -> seen.host
    }
    val title = when {
        seen.phone != null -> stringResource(R.string.screen_watch_title, seen.who, stringResource(R.string.screen_phone_on, seen.phone, name))
        seen.host == ScreenWatchLogic.HERE -> stringResource(R.string.screen_watch_title_here, seen.who)
        seen.host == ScreenWatchLogic.THIS_PHONE -> stringResource(R.string.screen_watch_title_phone, seen.who)
        else -> stringResource(R.string.screen_watch_title, seen.who, name)
    }
    val elsewhere = seen.host != ScreenWatchLogic.THIS_PHONE
    Column(
        Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 6.dp).border(2.dp, Mts.BrandBlue, RoundedCornerShape(16.dp)).padding(12.dp).testTag("screen-watch"),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text(title, Modifier.weight(1f), style = HqType.BodySmBold, color = Mts.Ink)
            if (elsewhere) TextButton(onToggle) { Text(stringResource(if (ui.open) R.string.screen_watch_hide else R.string.screen_watch_show), style = HqType.Caption, color = Mts.InkMuted) }
        }
        val picture = ui.picture
        if (elsewhere && ui.open) {
            if (picture == null) {
                Text(stringResource(R.string.screen_looking), style = HqType.BodySm, color = Mts.InkMuted)
            } else {
                val shape = picture.width.toFloat() / picture.height
                Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                    Box(Modifier.heightIn(max = 200.dp).aspectRatio(shape)) {
                        Image(picture.asImageBitmap(), stringResource(R.string.screen_picture_label, name), Modifier.fillMaxSize())
                        seen.click?.let { (x, y) ->
                            val ring = Mts.BrandBlue
                            Canvas(Modifier.matchParentSize()) {
                                val at = Offset(x * size.width, y * size.height)
                                drawCircle(ring.copy(alpha = 0.25f), 12.dp.toPx(), at)
                                drawCircle(ring, 12.dp.toPx(), at, style = Stroke(2.dp.toPx()))
                            }
                        }
                    }
                }
            }
        }
        Column(Modifier.semantics { liveRegion = LiveRegionMode.Polite }) {
            Text(seen.step, style = HqType.BodySm, color = Mts.Ink)
            seen.before?.let { Text(stringResource(R.string.screen_watch_before, it), style = HqType.Caption, color = Mts.InkMuted) }
        }
        if (ui.stopFailed) Text(stringResource(R.string.walk_away_failed), style = HqType.BodySm, color = Mts.DangerText)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlineButton(stringResource(R.string.screen_watch_stop), Modifier.weight(1f).testTag("screen-watch-stop"), color = Mts.DangerText, onClick = onStop)
            if (elsewhere) OutlineButton(stringResource(R.string.screen_watch_take_over), Modifier.weight(1f).testTag("screen-watch-take-over"), onClick = onTakeOver)
        }
    }
}
