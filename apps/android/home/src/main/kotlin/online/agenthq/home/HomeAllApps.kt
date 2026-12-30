package online.agenthq.home

import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.ScrollableDefaults
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyGridState
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.rememberOverscrollEffect
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.ceil
import kotlinx.coroutines.launch

/** Fewer apps than this are quicker to scroll than to aim at a letter. */
private const val RAIL_MIN_APPS = 20
private const val RAIL_MIN_LETTERS = 5
private val RailWidth = 28.dp
private val RailTextSize = 11.sp
/** The height one letter needs at the usual font size. */
private val RailLetterHeight = 14.dp
private val BubbleSize = 64.dp
private val BubbleTextSize = 30.sp
/** The "All apps" heading is the list's first item. */
private const val HEADER_ITEMS = 1

/** A letter on the rail and where its apps start in the list. */
internal data class AppSection(val letter: String, val index: Int)

/** The first app under each letter, in list order. [names] are lower case without accents; digits and signs are "#". */
internal fun appSections(names: List<String>): List<AppSection> {
    val seen = LinkedHashMap<String, Int>()
    names.forEachIndexed { index, name ->
        val first = name.firstOrNull()
        val letter = if (first != null && first.isLetter()) first.uppercase() else "#"
        if (letter !in seen) seen[letter] = index
    }
    return seen.map { AppSection(it.key, it.value) }
}

/** Which of [count] letters sits at [y] on a rail [height] tall. */
internal fun railSlot(y: Float, height: Int, count: Int): Int =
    if (height <= 0 || count <= 0) 0 else (y / height * count).toInt().coerceIn(0, count - 1)

/** Every app by name, with a letter rail down the far edge once there are enough to need it. */
@Composable
internal fun AlphabeticalApps(
    apps: List<LaunchableApp>,
    reduceMotion: Boolean,
    launch: (LaunchableApp) -> Unit,
    search: (() -> Unit)? = null,
    loading: Boolean = false,
) {
    val title = stringResource(R.string.all_apps)
    val list = rememberLazyGridState()
    val returns = LocalHomeReturns.current
    var answered by rememberSaveable { mutableStateOf(returns) }
    LaunchedEffect(returns) {
        if (returns == answered) return@LaunchedEffect
        answered = returns
        list.scrollToItem(0)
    }
    val sections = remember(apps) { appSections(apps.map { it.search.plain }) }
    val rail = apps.size >= RAIL_MIN_APPS && sections.size >= RAIL_MIN_LETTERS
    var held by remember { mutableStateOf<String?>(null) }
    BoxWithConstraints(Modifier.fillMaxSize().semantics { paneTitle = title }) {
        // One column on a phone, and as many as fit on a tablet, so the names are not a thin line down one side.
        val columns = (maxWidth / Tokens.AppColumn).toInt().coerceAtLeast(1)
        LazyVerticalGrid(
            GridCells.Fixed(columns),
            Modifier.fillMaxSize().padding(end = if (rail) RailWidth else 0.dp),
            state = list,
            overscrollEffect = if (reduceMotion) null else rememberOverscrollEffect(),
            flingBehavior = if (reduceMotion) NoScrollFling else ScrollableDefaults.flingBehavior(),
        ) {
            item(span = { GridItemSpan(maxLineSpan) }) {
                Row(Modifier.fillMaxWidth(), Arrangement.SpaceBetween, Alignment.CenterVertically) {
                    SearchHeading(title)
                    if (search != null) HomeButton(stringResource(R.string.search_app_list), search)
                }
            }
            appCells(apps, launch)
            if (loading) item(span = { GridItemSpan(maxLineSpan) }) { SearchHeading(stringResource(R.string.apps_loading)) }
        }
        if (rail) {
            LetterRail(sections, held, list, Modifier.align(Alignment.CenterEnd)) { held = it }
            held?.let { LetterBubble(it, Modifier.align(Alignment.Center)) }
        }
    }
}

/** Touch or slide to jump to a letter. TalkBack users scroll the list itself, so the rail is not read out. */
@Composable
private fun LetterRail(
    sections: List<AppSection>,
    held: String?,
    list: LazyGridState,
    modifier: Modifier,
    hold: (String?) -> Unit,
) {
    val scope = rememberCoroutineScope()
    val haptics = LocalHapticFeedback.current
    val scale = LocalDensity.current.fontScale
    BoxWithConstraints(modifier.width(RailWidth).fillMaxHeight().padding(vertical = Tokens.Inset)) {
        // With little room, only every few letters are written; touching still reaches them all.
        val every = ceil((RailLetterHeight * scale.coerceAtLeast(1f) * sections.size) / maxHeight).toInt().coerceAtLeast(1)
        Column(
            Modifier.fillMaxSize().testTag("home-rail").clearAndSetSemantics {}.pointerInput(sections) {
                awaitEachGesture {
                    var at = -1
                    fun jump(y: Float) {
                        val slot = railSlot(y, size.height, sections.size)
                        if (slot == at) return
                        at = slot
                        val section = sections[slot]
                        haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                        hold(section.letter)
                        // The first letter keeps the heading in view.
                        val item = if (section.index == 0) 0 else section.index + HEADER_ITEMS
                        scope.launch { list.scrollToItem(item) }
                    }
                    try {
                        // Taken here, so the pager beside it does not turn the page under the finger.
                        val down = awaitFirstDown().also { it.consume() }
                        jump(down.position.y)
                        while (true) {
                            val change = awaitPointerEvent().changes.firstOrNull { it.id == down.id } ?: break
                            change.consume()
                            if (!change.pressed) break
                            jump(change.position.y)
                        }
                    } finally {
                        hold(null)
                    }
                }
            },
        ) {
            sections.forEachIndexed { index, section ->
                Box(Modifier.fillMaxWidth().weight(1f), contentAlignment = Alignment.Center) {
                    if (index % every == 0 || section.letter == held) {
                        BasicText(
                            section.letter,
                            style = TextStyle(
                                fontFamily = Tokens.Font,
                                color = if (section.letter == held) Tokens.BrandGreen else Tokens.Muted,
                                fontSize = RailTextSize,
                            ),
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun LetterBubble(letter: String, modifier: Modifier) {
    Box(
        modifier.size(BubbleSize).background(Tokens.Panel, CircleShape).clearAndSetSemantics {},
        contentAlignment = Alignment.Center,
    ) {
        BasicText(letter, style = TextStyle(fontFamily = Tokens.Font, color = Tokens.BrandGreen, fontSize = BubbleTextSize))
    }
}
