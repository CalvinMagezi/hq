package online.agenthq.home

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.sp

@Composable
internal fun HqStrip(state: HqState, locked: Boolean, openHq: (() -> Unit)?, note: String? = null) {
    val shape = RoundedCornerShape(Tokens.LargeRadius)
    val agents = state.agents.map(HqAgent::state)
    val click = if (openHq == null) Modifier else Modifier.clickable(role = Role.Button, onClick = openHq)
    Column(
        Modifier.fillMaxWidth().clip(shape).background(Tokens.Panel.copy(alpha = Tokens.PanelOpacity))
            .border(Dp.Hairline, Tokens.Hairline, shape).then(click)
            .heightIn(min = Tokens.TouchTarget).padding(Tokens.Inset),
        verticalArrangement = Arrangement.spacedBy(Tokens.Gap),
    ) {
        BasicText(
            if (state.approvals == 0) stringResource(R.string.nothing_needs_you)
            else pluralStringResource(R.plurals.approvals_needed, state.approvals, state.approvals),
            style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Ink, fontSize = 16.sp),
        )
        // With no helpers there is nothing to count or dot, and an empty line would only pad the card.
        if (agents.isNotEmpty() && locked) {
            BasicText(
                stringResource(
                    R.string.agent_counts,
                    agents.count { it == AgentState.WORKING },
                    agents.count { it == AgentState.IDLE },
                    agents.count { it == AgentState.WAITING },
                ),
                style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Muted, fontSize = 12.sp),
            )
        } else if (agents.isNotEmpty()) {
            AgentDots(agents)
        }
        if (note != null) {
            BasicText(note, style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Waiting, fontSize = 12.sp))
        }
    }
}

/** What the strip says when the facts on screen are from before HQ went away. */
@Composable
internal fun reconnectingNote(minutes: Long): String {
    return when {
        minutes < 1 -> stringResource(R.string.hq_reconnecting)
        minutes < 60 -> stringResource(R.string.hq_reconnecting_minutes, minutes)
        else -> stringResource(R.string.hq_reconnecting_hours, minutes / 60)
    }
}

/** Holds the strip's place until HQ first answers. Still, so it costs no battery while it waits. */
@Composable
internal fun HqConnecting(openHq: (() -> Unit)?) {
    val shape = RoundedCornerShape(Tokens.LargeRadius)
    val click = if (openHq == null) Modifier else Modifier.clickable(role = Role.Button, onClick = openHq)
    Column(
        Modifier.fillMaxWidth().clip(shape).background(Tokens.Panel.copy(alpha = Tokens.PanelOpacity))
            .border(Dp.Hairline, Tokens.Hairline, shape).then(click)
            .heightIn(min = Tokens.TouchTarget).padding(Tokens.Inset).testTag("home-hq-connecting"),
        verticalArrangement = Arrangement.spacedBy(Tokens.Gap),
    ) {
        BasicText(
            stringResource(R.string.hq_connecting),
            style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Muted, fontSize = 14.sp),
        )
        SKELETON_LINES.forEach { width ->
            Box(Modifier.fillMaxWidth(width).height(Tokens.Gap).background(Tokens.Hairline, CircleShape))
        }
    }
}

private val SKELETON_LINES = listOf(0.7f, 0.45f)

@Composable
private fun AgentDots(agents: List<AgentState>) {
    Row(
        Modifier.horizontalScroll(rememberScrollState()),
        horizontalArrangement = Arrangement.spacedBy(Tokens.Gap),
    ) {
        agents.forEach { state ->
            val label = stringResource(state.label)
            Box(Modifier.size(Tokens.Gap).background(state.color, CircleShape)
                .semantics { contentDescription = label })
        }
    }
}

internal val AgentState.color: Color
    get() = when (this) {
        AgentState.WORKING -> Tokens.BrandBlue
        AgentState.IDLE -> Tokens.Muted
        AgentState.WAITING -> Tokens.Waiting
    }

internal val AgentState.label: Int
    get() = when (this) {
        AgentState.WORKING -> R.string.agent_working
        AgentState.IDLE -> R.string.agent_idle
        AgentState.WAITING -> R.string.agent_waiting
    }
