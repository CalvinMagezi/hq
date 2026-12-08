package example.hq.spike.ui.shell

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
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
 * stays where it was beneath a scrim. A tap on the scrim, Back, or the pill again puts it away. While it is open the thread shows
 * a stub where a request is waiting here, so a request has one live answer button on the screen, not two.
 */
@Composable
fun NeedsLayer(onClose: () -> Unit, content: @Composable () -> Unit) {
    val top = with(LocalDensity.current) { WindowInsets.statusBars.getTop(this).toDp() } + HeadHeight
    Box(Modifier.fillMaxSize().testTag("needs-layer")) {
        Box(
            Modifier.fillMaxSize().background(Color.Black.copy(alpha = 0.5f))
                .clickable(interactionSource = remember { MutableInteractionSource() }, indication = null, onClickLabel = stringResource(R.string.signin_sheet_close), onClick = onClose),
        )
        Column(
            Modifier.fillMaxSize().padding(top = top).clip(RoundedCornerShape(topStart = LayerRadius, topEnd = LayerRadius))
                .background(Mts.Surface100).consumeTouches(),
        ) {
            Box(Modifier.padding(top = 8.dp, bottom = 4.dp).align(Alignment.CenterHorizontally).width(36.dp).height(4.dp).background(Mts.Line, RoundedCornerShape(2.dp)))
            Box(Modifier.weight(1f).background(Mts.Surface000).navigationBarsPadding()) { content() }
        }
    }
}
