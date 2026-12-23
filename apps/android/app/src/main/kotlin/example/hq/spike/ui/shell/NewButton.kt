package example.hq.spike.ui.shell

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/**
 * The green button that starts something new, over the bottom corner of a place's list.
 *
 * Over a list long enough to scroll it is a plus in a circle, because the full words lie on top of a row and hide its
 * buttons. Over a short list, or with no [list], there is room for the words and they are shown. The words are always read out.
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun NewButton(label: String, list: LazyListState?, modifier: Modifier = Modifier, longLabel: String? = null, onLongClick: (() -> Unit)? = null, onClick: () -> Unit) {
    val haptic = LocalHapticFeedback.current
    // A list that has not been measured yet counts as long, so a long one does not open with the words and then drop them.
    val wide by remember(list) { derivedStateOf { list == null || (!list.canScrollForward && !list.canScrollBackward && list.layoutInfo.viewportSize.height > 0) } }
    Row(
        modifier.defaultMinSize(56.dp, 56.dp).clip(CircleShape).background(Mts.BrandGreen)
            .combinedClickable(role = Role.Button, onLongClickLabel = longLabel, onLongClick = onLongClick?.let { go -> { haptic.performHapticFeedback(HapticFeedbackType.LongPress); go() } }, onClick = onClick)
            .semantics { contentDescription = label }.padding(horizontal = 16.dp),
        horizontalArrangement = Arrangement.Center, verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(HqIcons.Plus, null, Modifier.size(24.dp), tint = Mts.OnGreen)
        AnimatedVisibility(wide) { Text(label, style = HqType.BodySmBold, color = Mts.OnGreen, modifier = Modifier.padding(start = 8.dp, end = 8.dp).clearAndSetSemantics {}) }
    }
}
