package example.hq.spike.ui.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.Advice
import example.hq.spike.data.AdviceRunning
import example.hq.spike.data.AdviceVerdict
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

private val ChipShape = RoundedCornerShape(12.dp)

private fun AdviceVerdict.color(): Color = when (this) {
    AdviceVerdict.LooksSolid -> Mts.BrandGreen
    AdviceVerdict.Concerns -> Mts.Amber
    AdviceVerdict.Rethink -> Mts.Danger
}

private fun AdviceVerdict.label(): Int = when (this) {
    AdviceVerdict.LooksSolid -> R.string.advice_verdict_looks_solid
    AdviceVerdict.Concerns -> R.string.advice_verdict_concerns
    AdviceVerdict.Rethink -> R.string.advice_verdict_rethink
}

/** Second opinions under a saved or just-finished reply, one chip each. */
@Composable
fun AdviceChips(advice: List<Advice>, modifier: Modifier = Modifier) {
    if (advice.isEmpty()) return
    Column(modifier, verticalArrangement = Arrangement.spacedBy(8.dp)) { advice.forEach { AdviceChip(it) } }
}

/**
 * One advisor's verdict: collapsed it is the verdict, who gave it, the lens and a one-line headline; a tap opens the whole headline,
 * the points, the blind spots and who answered and how long it took. The verdict is also said in words, never by colour alone.
 */
@Composable
fun AdviceChip(advice: Advice, modifier: Modifier = Modifier) {
    var open by rememberSaveable(advice.callId) { mutableStateOf(false) }
    val tint = advice.verdict.color()
    val verdict = stringResource(advice.verdict.label())
    val summary = stringResource(R.string.advice_chip_description, verdict, advice.advisor, advice.lens, advice.headline)
    val state = stringResource(if (open) R.string.inbox_update_expanded else R.string.inbox_update_collapsed)
    Column(modifier.fillMaxWidth().clip(ChipShape).background(Mts.Surface200).border(1.dp, Mts.Hairline, ChipShape)) {
        Row(
            Modifier.fillMaxWidth().defaultMinSize(minHeight = 48.dp).clickable(role = Role.Button) { open = !open }
                .semantics(mergeDescendants = true) { contentDescription = summary; stateDescription = state }
                .padding(horizontal = 12.dp, vertical = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(if (advice.verdict == AdviceVerdict.LooksSolid) HqIcons.Check else HqIcons.Warning, null, Modifier.size(18.dp), tint = tint)
            Column(Modifier.weight(1f)) {
                Text(
                    stringResource(R.string.advice_chip_title, advice.advisor, advice.lens), style = HqType.ToolLine, color = Mts.InkMuted,
                    maxLines = 1, overflow = TextOverflow.Ellipsis,
                )
                Text(
                    advice.headline, style = HqType.BodySmBold, color = Mts.Ink,
                    maxLines = if (open) Int.MAX_VALUE else 1, overflow = TextOverflow.Ellipsis,
                )
            }
            Text(verdict, style = HqType.ToolLine, color = tint, maxLines = 1)
            Icon(HqIcons.ChevronDown, null, Modifier.size(18.dp).rotate(if (open) 180f else 0f), tint = Mts.InkMuted)
        }
        if (open) {
            Column(Modifier.padding(start = 40.dp, end = 12.dp, bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                advice.points.forEach { Bullet(it) }
                if (advice.blindSpots.isNotEmpty()) {
                    Text(stringResource(R.string.advice_blind_spots), style = HqType.BodySmBold, color = Mts.Ink, modifier = Modifier.padding(top = 4.dp))
                    advice.blindSpots.forEach { Bullet(it) }
                }
                Text(
                    stringResource(R.string.advice_footer, advice.family, seconds(advice.durationMs)), style = HqType.ToolLine, color = Mts.InkMuted,
                    modifier = Modifier.padding(top = 4.dp),
                )
            }
        }
    }
}

@Composable
private fun Bullet(text: String) {
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Text("\u2022", style = HqType.BodySm, color = Mts.InkMuted)
        Text(text, style = HqType.BodySm, color = Mts.Ink, modifier = Modifier.weight(1f))
    }
}

/** The live line while an advisor has been asked and not answered; it goes when the answer arrives. */
@Composable
fun AdviceRunningLine(running: List<AdviceRunning>, modifier: Modifier = Modifier) {
    if (running.isEmpty()) return
    Column(modifier) {
        running.forEach { r ->
            Row(
                Modifier.fillMaxWidth().defaultMinSize(minHeight = 32.dp).semantics { liveRegion = LiveRegionMode.Polite },
                horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically,
            ) {
                Spinner(16)
                Text(stringResource(R.string.advice_running, r.advisor, r.lens), style = HqType.BodySm, color = Mts.InkMuted, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
    }
}

/** One decimal for the seconds an advisor took, so 1,250 ms reads "1.3". */
internal fun seconds(durationMs: Long): String = "%.1f".format(java.util.Locale.ROOT, durationMs / 1000.0)
