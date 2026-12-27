package example.hq.spike.ui.chat.blocks

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

private val BlockGap = 12.dp
private val HeadingGap = 8.dp
private val QuoteGap = 4.dp
private const val BIG_HEADING_MAX_LEVEL = 2

/** What a tap on a rich block can ask for. Plain functions so a block can be drawn from a fixed state. */
class BlockActions(
    val onOpenNote: (String) -> Unit = {},
    val onOpenChart: (ChartSpec) -> Unit = {},
    val onOpenTable: (Block.Table) -> Unit = {},
    val onOpenTasks: () -> Unit = {},
    val onCopied: () -> Unit = {},
    val onOpenFile: (Attachment) -> Unit = {},
    val onExportFile: (Attachment, String) -> Unit = { _, _ -> },
    val chipState: (String) -> ChipState = { ChipState.Ready },
    /** A tap on a long session or task id drawn as a short chip; null leaves ids as they are (a note's own text). */
    val onOpenId: ((String) -> Unit)? = null,
    /** Opens a topic a reply drew on, and with true puts the cursor in the composer to continue there; null while topics are off, so no chip is drawn. */
    val onOpenTopic: ((example.hq.spike.data.TopicRef, Boolean) -> Unit)? = null,
    /** Opens a topic's own chat on the Topics screen; null on an HQ without topic chats, where a card has nowhere to lead. */
    val onTopicChat: ((example.hq.spike.data.TopicRef) -> Unit)? = null,
    /** What goes on in a topic right now, by its id; null when nothing does. */
    val topicNow: (String) -> example.hq.spike.ui.chat.TopicNow? = { null },
    /** Opens a link the app owns (a Settings page from a settings card). */
    val onOpenLink: (String) -> Unit = {},
)

@Composable
fun BlockView(block: Block, actions: BlockActions) {
    when (block) {
        is Block.Paragraph -> RichText(block.text, HqType.Body, Mts.Ink, actions.onOpenNote, onOpenId = actions.onOpenId)
        is Block.Heading -> RichText(block.text, if (block.level <= BIG_HEADING_MAX_LEVEL) HqType.H2 else HqType.BodyBold, Mts.Ink, actions.onOpenNote, onOpenId = actions.onOpenId)
        is Block.Quote -> QuoteView { RichText(block.text, HqType.Body, Mts.InkMuted, actions.onOpenNote, onOpenId = actions.onOpenId) }
        is Block.Items -> ListView(block.items, actions.onOpenNote, actions.onOpenId)
        // In a note, a canvas block is the drawing it makes. In a chat message it stays the text that was written.
        is Block.Code -> LocalNotePath.current?.takeIf { block.lang == "canvas" }?.let { CanvasBoards(it) } ?: CodeBlockView(block.lang, block.text, actions.onCopied)
        is Block.ChartBlock -> ChartBlockView(block, actions)
        is Block.Table -> TableBlockView(block, actions.onOpenNote) { actions.onOpenTable(block) }
        is Block.Image -> VaultImageView(block.src)
        is Block.Sheet -> SheetBlockView(block, actions.onCopied)
        is Block.Tile -> TileBlockView(block)
        is Block.Plot -> PlotBlockView(block) { actions.onOpenChart(it) }
    }
}

@Composable
private fun ChartBlockView(block: Block.ChartBlock, actions: BlockActions) {
    val result = block.result
    when {
        !block.closed -> DrawingChart()
        result is ChartParse.Ok -> ChartCard(result.spec) { actions.onOpenChart(result.spec) }
        result is ChartParse.Bad -> ChartErrorCard(result.reason, block.source)
    }
}

/** Blocks one under another: 8 dp under a heading, 4 dp under a quote, 12 dp between the rest. */
@Composable
fun Blocks(blocks: List<Block>, actions: BlockActions, modifier: Modifier = Modifier) {
    Column(modifier) {
        blocks.forEachIndexed { i, block -> Box(Modifier.padding(top = blockGap(blocks, i))) { BlockView(block, actions) } }
    }
}

/** The space above block [i]: none at the top, a little under a heading or a quote, a normal gap otherwise. */
fun blockGap(blocks: List<Block>, i: Int): androidx.compose.ui.unit.Dp =
    when { i == 0 -> 0.dp; blocks[i - 1] is Block.Heading -> HeadingGap; blocks[i - 1] is Block.Quote -> QuoteGap; else -> BlockGap }

/** A reply's text as blocks, in the order it was written. */
@Composable
fun ReplyBody(text: String, actions: BlockActions, modifier: Modifier = Modifier, streaming: Boolean = false) {
    // Each update of a streamed reply keeps the blocks that did not change, so only the growing one is drawn again.
    val held = remember { HeldBlocks() }
    val blocks = remember(text, streaming) { shareBlocks(held.blocks, parseBlocks(text, streaming)).also { held.blocks = it } }
    Blocks(blocks, actions, modifier)
}

private class HeldBlocks { var blocks: List<Block> = emptyList() }

/** The notes and tasks a finished reply made, under its text. */
@Composable
fun ReplyCards(cards: StepCards, age: String, actions: BlockActions, modifier: Modifier = Modifier) {
    if (cards.isEmpty) return
    Column(modifier, verticalArrangement = Arrangement.spacedBy(BlockGap)) {
        cards.written.forEach { NoteCardView(it, age) { actions.onOpenNote(it.path) } }
        if (cards.read.isNotEmpty()) ReadNotes(cards.read, actions.chipState, actions.onOpenNote)
        cards.tasks.forEach { TaskCardView(it, actions.onOpenTasks) }
    }
}
