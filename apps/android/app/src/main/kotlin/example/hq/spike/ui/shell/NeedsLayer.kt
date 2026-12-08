package example.hq.spike.ui.shell

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ui.theme.Mts

private val LayerRadius = 28.dp
private val HeadHeight = 64.dp

/**
 * "Needs you" as a sheet over the Chat: it starts under the head, so the pill and the usage line stay on screen, and the thread
 * stays where it was beneath a scrim. A tap on the scrim, Back, or the pill again puts it away, and so does pulling it down by
 * its handle or by its list when the list is at the top; it follows the finger and goes or springs back when the finger lifts.
 * While it is open the thread shows a stub where a request is waiting here, so a request has one live answer button on the
 * screen, not two.
 *
 * [open] is what the shell wants: true slides the layer up, false slides it down and then calls [onClosed], which is when the
 * shell stops composing it. A pull or a tap on the scrim only asks, through [onDismiss]; the shell flips [open] and the layer
 * moves on from wherever the finger left it.
 */
@Composable
fun NeedsLayer(open: Boolean, onDismiss: () -> Unit, onClosed: () -> Unit, content: @Composable () -> Unit) {
    val top = with(LocalDensity.current) { WindowInsets.statusBars.getTop(this).toDp() } + HeadHeight
    val motion = rememberSheetMotion()
    val latestClosed by rememberUpdatedState(onClosed)
    LaunchedEffect(open) { if (open) motion.open() else motion.animateTo(0f) { latestClosed() } }
    Box(Modifier.fillMaxSize().testTag("needs-layer")) {
        Box(
            Modifier.fillMaxSize().scrimLayer(motion).background(Color.Black.copy(alpha = 0.5f))
                .clickable(interactionSource = remember { MutableInteractionSource() }, indication = null, onClickLabel = stringResource(R.string.signin_sheet_close), onClick = onDismiss),
        )
        Column(
            Modifier.fillMaxSize().padding(top = top).sheetLayer(motion).sheetScroll(motion, onDismiss)
                .clip(RoundedCornerShape(topStart = LayerRadius, topEnd = LayerRadius)).background(Mts.Surface100).consumeTouches(),
        ) {
            Box(Modifier.fillMaxWidth().testTag("needs-handle").sheetHandle(motion, onDismiss).padding(top = 8.dp, bottom = 4.dp)) {
                Box(Modifier.align(Alignment.Center).width(36.dp).height(4.dp).background(Mts.Line, RoundedCornerShape(2.dp)))
            }
            Box(Modifier.weight(1f).background(Mts.Surface000).navigationBarsPadding()) { content() }
        }
    }
}
