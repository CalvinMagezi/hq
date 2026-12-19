package online.agenthq.keys

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.sp

@Composable
internal fun KeyboardView(layout: KeyboardLayout, onKey: (Key) -> Unit) {
    val gap = Tokens.Gap / 2
    CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
        Column(
            modifier = Modifier.fillMaxWidth().background(Tokens.Ground).padding(gap),
            verticalArrangement = Arrangement.spacedBy(gap),
        ) {
            for (row in layout.rows()) {
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(gap)) {
                    for (key in row) {
                        KeyboardKey(key, layout, Modifier.weight(key.weight)) { onKey(key) }
                    }
                }
            }
        }
    }
}

@Composable
private fun KeyboardKey(key: Key, layout: KeyboardLayout, modifier: Modifier, onClick: () -> Unit) {
    val isShift = key.action == KeyAction.SHIFT
    val highlighted = isShift && layout.shifted
    val description = when (key.action) {
        KeyAction.SHIFT -> stringResource(R.string.shift)
        KeyAction.SWITCH_PAGE -> stringResource(if (layout.symbols) R.string.show_letters else R.string.show_symbols)
        KeyAction.BACKSPACE -> stringResource(R.string.backspace)
        KeyAction.ENTER -> stringResource(R.string.enter)
        KeyAction.HIDE -> stringResource(R.string.hide_keyboard)
        KeyAction.TEXT -> if (key.label == " ") stringResource(R.string.space) else key.label
    }
    Box(
        modifier = modifier.heightIn(min = Tokens.TouchTarget)
            .clip(RoundedCornerShape(Tokens.SmallRadius))
            .background(if (highlighted) Tokens.BrandBlue else Tokens.Panel)
            .clickable(role = Role.Button, onClick = onClick)
            .semantics {
                contentDescription = description
                if (isShift) selected = highlighted
            },
        contentAlignment = Alignment.Center,
    ) {
        BasicText(key.label, style = TextStyle(color = if (highlighted) Tokens.Ground else Tokens.Ink, fontSize = 18.sp))
    }
}
