package online.agenthq.home

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.FlingBehavior
import androidx.compose.foundation.gestures.ScrollScope
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.sp

internal object NoScrollFling : FlingBehavior {
    override suspend fun ScrollScope.performFling(initialVelocity: Float): Float = 0f
}

@Composable
internal fun ModePills(mode: Mode, setMode: (Mode) -> Unit) {
    FlowRow(
        Modifier.selectableGroup(),
        horizontalArrangement = Arrangement.spacedBy(Tokens.Gap),
        verticalArrangement = Arrangement.spacedBy(Tokens.Gap),
    ) {
        Mode.entries.forEach { option -> ModePill(option, mode == option) { setMode(option) } }
    }
}

@Composable
private fun ModePill(mode: Mode, selected: Boolean, choose: () -> Unit) {
    val label = when (mode) {
        Mode.Normal -> R.string.mode_normal
        Mode.Focus -> R.string.mode_focus
        Mode.Meeting -> R.string.mode_meeting
    }
    val border = if (selected) Tokens.BrandBlue else Tokens.Hairline
    Box(
        Modifier.clip(CircleShape).background(Tokens.Panel).border(Tokens.PanelBorder, border, CircleShape)
            .sizeIn(minWidth = Tokens.TouchTarget, minHeight = Tokens.TouchTarget)
            .selectable(selected, role = Role.RadioButton, onClick = choose).padding(horizontal = Tokens.Inset),
        contentAlignment = Alignment.Center,
    ) {
        BasicText(stringResource(label), style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Ink, fontSize = 14.sp))
    }
}

@Composable
internal fun FocusNotice(turnOff: () -> Unit) {
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        PanelDetail(stringResource(R.string.focus_on), Modifier.weight(1f))
        HomeButton(stringResource(R.string.turn_off_focus), turnOff, Modifier.clip(CircleShape).background(Tokens.Panel))
    }
}

@Composable
internal fun ActingChipSlot(acting: Boolean, onStop: () -> Unit) {
    val stop = actingChipStop(acting, onStop)
    Box(Modifier.fillMaxWidth().heightIn(min = Tokens.ActingSlot), contentAlignment = Alignment.CenterStart) {
        if (stop == null) return@Box
        Row(
            Modifier.clip(CircleShape).background(Tokens.Panel).padding(start = Tokens.Inset),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            PanelDetail(stringResource(R.string.hq_is_acting), Modifier.weight(1f, fill = false))
            HomeButton(stringResource(R.string.acting_stop), stop)
        }
    }
}
