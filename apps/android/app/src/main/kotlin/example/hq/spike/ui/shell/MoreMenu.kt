package example.hq.spike.ui.shell

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Motion
import example.hq.spike.ui.theme.Mts

/**
 * The More menu: under 360 dp the head has room for one button beside the Needs-you count, so Search, Spending and Settings
 * fold into the menu it opens (board N-R-340-Chat). From 360 dp up they stay where they are.
 */
object MoreMenu {
    enum class Entry { Search, Spending, Settings }

    /** The rows, top to bottom: Search only where the place has a search, Spending only while HQ can say what it costs. Settings is always there. */
    fun rows(showSearch: Boolean, spending: Boolean): List<Entry> = buildList {
        if (showSearch) add(Entry.Search)
        if (spending) add(Entry.Spending)
        add(Entry.Settings)
    }
}

private val Scrim = Color.Black.copy(alpha = 0.62f)

/**
 * The open menu, over a dimmed screen, hanging from the head's top right corner. [spendingHint] is what is left on the AI service
 * ("$12.40 left") and is left out when HQ has none to say; a null [onSpending] leaves the Spending row out.
 */
@Composable
fun MoreMenuLayer(
    showSearch: Boolean, onSearch: () -> Unit, onSpending: (() -> Unit)?, spendingHint: String?, onSettings: () -> Unit, updateDot: Boolean, onClose: () -> Unit,
) {
    BackHandler(onBack = onClose)
    val label = stringResource(R.string.more_menu)
    // The dim and the menu fade in over [Motion.FAST_MS], each on its own so no full-screen layer is needed.
    val appear = remember { Animatable(0f) }
    LaunchedEffect(Unit) { appear.animateTo(1f, tween(Motion.FAST_MS, easing = Motion.Enter)) }
    Box(Modifier.fillMaxSize()) {
        Box(Modifier.fillMaxSize().graphicsLayer { alpha = appear.value }.background(Scrim).clickable(interactionSource = remember { MutableInteractionSource() }, indication = null, onClick = onClose))
        val shape = RoundedCornerShape(16.dp)
        Column(
            Modifier.align(Alignment.TopEnd).statusBarsPadding().padding(top = 60.dp, end = 8.dp).width(272.dp).graphicsLayer { alpha = appear.value }
                .background(Mts.Surface100, shape).border(1.dp, Mts.Line, shape).padding(6.dp)
                .semantics { contentDescription = label }.testTag("more-menu"),
        ) {
            for (row in MoreMenu.rows(showSearch, onSpending != null)) {
                when (row) {
                    MoreMenu.Entry.Search -> Item(HqIcons.Search, stringResource(R.string.more_search), null, false) { onClose(); onSearch() }
                    MoreMenu.Entry.Spending -> Item(HqIcons.Card, stringResource(R.string.more_spending_item), spendingHint, false) { onClose(); onSpending?.invoke() }
                    MoreMenu.Entry.Settings -> Item(HqIcons.Gear, stringResource(R.string.settings_title), null, updateDot) { onClose(); onSettings() }
                }
            }
        }
    }
}

@Composable
private fun Item(icon: ImageVector, text: String, hint: String?, dot: Boolean, onClick: () -> Unit) {
    val dotWords = stringResource(R.string.upd_gear_dot)
    Row(
        Modifier.clip(RoundedCornerShape(12.dp)).clickable(role = Role.Button, onClick = onClick).heightIn(min = 52.dp).padding(horizontal = 12.dp)
            .then(if (dot) Modifier.semantics { contentDescription = dotWords } else Modifier),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Icon(icon, null, Modifier.size(24.dp), tint = Mts.Ink)
        Text(text, style = HqType.BodyBold, color = Mts.Ink, maxLines = 1)
        // The name is never cut for the hint: at large text the hint gives way.
        if (hint == null) Spacer(Modifier.weight(1f))
        else Text(hint, style = HqType.BodySm, color = Mts.InkMuted, maxLines = 1, overflow = TextOverflow.Ellipsis, textAlign = TextAlign.End, modifier = Modifier.weight(1f).padding(start = 8.dp))
        if (dot) Box(Modifier.size(8.dp).background(Mts.BrandBlue, CircleShape).testTag("more-update-dot"))
    }
}
