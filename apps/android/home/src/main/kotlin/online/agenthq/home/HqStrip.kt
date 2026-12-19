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
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.sp

@Composable
internal fun HqStrip(state: HqState, locked: Boolean, openHq: (() -> Unit)?) {
    val shape = RoundedCornerShape(Tokens.LargeRadius)
    val agents = state.agents.map(HqAgent::state)
    val click = if (openHq == null) Modifier else Modifier.clickable(role = Role.Button, onClick = openHq)
    Column(
        Modifier.fillMaxWidth().background(Tokens.Panel.copy(alpha = Tokens.PanelOpacity), shape)
            .border(Dp.Hairline, Tokens.Hairline, shape).then(click)
            .heightIn(min = Tokens.TouchTarget).padding(Tokens.Inset),
        verticalArrangement = Arrangement.spacedBy(Tokens.Gap),
    ) {
        BasicText(
            pluralStringResource(R.plurals.approvals_needed, state.approvals, state.approvals),
            style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Ink, fontSize = 16.sp),
        )
        if (locked) {
            BasicText(
                stringResource(
                    R.string.agent_counts,
                    agents.count { it == AgentState.WORKING },
                    agents.count { it == AgentState.IDLE },
                    agents.count { it == AgentState.WAITING },
                ),
                style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Muted, fontSize = 12.sp),
            )
        } else {
            AgentDots(agents)
        }
    }
}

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
