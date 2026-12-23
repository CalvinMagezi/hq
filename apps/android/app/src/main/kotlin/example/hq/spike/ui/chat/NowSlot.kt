package example.hq.spike.ui.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleResumeEffect
import example.hq.spike.R
import example.hq.spike.ui.shell.AttentionGate
import example.hq.spike.ui.shell.AttentionKind
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import kotlinx.coroutines.delay

private val NowShape = RoundedCornerShape(20.dp)

/**
 * What HQ says while the chat is idle, in the one slot above the composer: at most two pills. A tap sends the request, the cross
 * hides it for a few days, and an open matter has a tick that marks it done for good. The caller draws nothing when there is none.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun NowSlot(items: List<NowSuggestion>, onPick: (NowSuggestion) -> Unit, onAnswer: (NowSuggestion, String) -> Unit) {
    if (items.isEmpty()) return
    AttentionGate(AttentionKind.Pills, "now-" + items.joinToString(",") { it.key }) {
        FlowRow(
            Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            items.forEach { s ->
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Row(
                        Modifier.weight(1f, fill = false).heightIn(min = 48.dp).clip(NowShape).background(Mts.Surface100).border(1.dp, Mts.Line, NowShape)
                            .clickable(role = Role.Button) { onPick(s) }.padding(horizontal = 14.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) { Text(s.label, style = HqType.BodySm, color = Mts.Ink) }
                    if (NowSuggestions.canFinish(s)) NowTap("✓", stringResource(R.string.chat_now_done)) { onAnswer(s, NowSuggestions.DONE) }
                    NowTap("×", stringResource(R.string.chat_now_dismiss)) { onAnswer(s, NowSuggestions.DISMISSED) }
                }
            }
        }
    }
}

@Composable
private fun NowTap(glyph: String, description: String, onClick: () -> Unit) {
    Row(
        Modifier.defaultMinSize(minWidth = 48.dp, minHeight = 48.dp).clickable(role = Role.Button, onClick = onClick).semantics { contentDescription = description },
        horizontalArrangement = Arrangement.Center,
        verticalAlignment = Alignment.CenterVertically,
    ) { Text(glyph, style = HqType.BodySm, color = Mts.Ink) }
}

/**
 * The clock the quiet gap is read against: it ticks once when [showAt] arrives and again when the app comes back to the front,
 * so the pills appear on their own after the gap and on return, without a timer running in between.
 */
@Composable
fun rememberNowClock(showAt: Long): Long {
    var clock by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(showAt) {
        val wait = showAt - System.currentTimeMillis()
        if (wait > 0) delay(wait)
        clock = System.currentTimeMillis()
    }
    LifecycleResumeEffect(Unit) {
        clock = System.currentTimeMillis()
        onPauseOrDispose {}
    }
    return clock
}
