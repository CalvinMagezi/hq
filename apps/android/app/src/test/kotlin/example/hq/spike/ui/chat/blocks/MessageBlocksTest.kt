package example.hq.spike.ui.chat.blocks

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class MessageBlocksTest {
    @Test fun aChartFenceThatNeverClosedIsShownAsItIsOnceTheReplyIsFinished() {
        val md = "Here it is:\n```chart\n{\"type\":\"bar\",\"labels\":[\"a\""
        assertFalse((parseBlocks(md, streaming = true).last() as Block.ChartBlock).closed)
        assertTrue((parseBlocks(md, streaming = false).last() as Block.ChartBlock).closed)
        assertTrue((parseBlocks("```kotlin\nval x = 1", streaming = false).single() as Block.Code).closed)
    }

    @Test fun theBoardsTableParsesWithRightAlignedColumns() {
        val md = "Three runs finished.\n\n|Run|Result|Time|\n|---|---|---:|\n|Run 1|Passed|2 h 10 m|\n|Run 3|Failed|41 m|\n\nThe latest run:"
        val blocks = parseBlocks(md)
        assertEquals(Block.Paragraph("Three runs finished."), blocks[0])
        val t = blocks[1] as Block.Table
        assertEquals(listOf("Run", "Result", "Time"), t.headers)
        assertEquals(listOf(Align.Start, Align.Start, Align.End), t.aligns)
        assertEquals(listOf("Run 3", "Failed", "41 m"), t.rows[1])
        assertEquals(Block.Paragraph("The latest run:"), blocks[2])
    }

    @Test fun aChartFenceBecomesAChartAndAnUnclosedOneSaysItIsStillArriving() {
        val closed = parseBlocks("```chart\n{\"type\":\"bar\",\"labels\":[\"a\"],\"series\":[{\"name\":\"s\",\"values\":[2]}]}\n```") .single() as Block.ChartBlock
        assertTrue(closed.result is ChartParse.Ok)
        val open = parseBlocks("Here:\n```chart\n{\"type\":\"bar\",\"lab", streaming = true).last() as Block.ChartBlock
        assertFalse(open.closed)
    }

    @Test fun aBadChartKeepsItsSourceAndReason() {
        val b = parseBlocks("```chart\n{\"type\":\"bar\",\"labels\":[\"A\",\"B\",\"C\"],\"series\":[{\"name\":\"Runs\",\"values\":[4,7]}]}\n```").single() as Block.ChartBlock
        assertTrue((b.result as ChartParse.Bad).reason.contains("series 1 needs 3 values"))
        assertTrue(b.source.contains("\"Runs\""))
    }

    @Test fun mermaidPieBecomesAChartAndOtherMermaidStaysCode() {
        assertTrue(parseBlocks("```mermaid\npie\n  \"a\" : 1\n  \"b\" : 3\n```").single() is Block.ChartBlock)
        assertTrue(parseBlocks("```mermaid\ngraph TD\n A-->B\n```").single() is Block.Code)
    }

    @Test fun codeQuoteChecklistListAndImage() {
        val md = "To check:\n\n```bash\nadb devices\n```\n\n> Samsung may undo this.\n\n- [x] Allow background activity\n- [ ] Turn off automatic removal\n\n1. Open Settings\n2. Find HQ\n\n![a diagram](https://example.com/x.png)"
        val b = parseBlocks(md)
        assertEquals(Block.Code("bash", "adb devices", true), b[1])
        assertEquals(Block.Quote("Samsung may undo this."), b[2])
        assertEquals(Block.Items(listOf(ListItem(0, "Allow background activity", checked = true), ListItem(0, "Turn off automatic removal", checked = false))), b[3])
        assertEquals(Block.Items(listOf(ListItem(0, "Open Settings", number = 1), ListItem(0, "Find HQ", number = 2))), b[4])
        assertEquals(Block.Image("a diagram", "https://example.com/x.png"), b[5])
    }

    @Test fun headingsAndPlainTextKeepTheirOrder() {
        val b = parseBlocks("## Samsung battery steps\n\nDo these four things.\nThen test.")
        assertEquals(Block.Heading(2, "Samsung battery steps"), b[0])
        assertEquals(Block.Paragraph("Do these four things.\nThen test."), b[1])
    }

    @Test fun noteReferencesFollowTheWebRules() {
        assertEquals("Notebooks/Projects/Plan.md", NoteRefs.fromCode("Notebooks/Projects/Plan.md"))
        assertNull(NoteRefs.fromCode("README.md"))
        assertNull(NoteRefs.fromCode("a/b.md and more"))
        assertEquals("Notes/A B.md", NoteRefs.fromLink("Notes/A%20B.md#top"))
        assertEquals("Notes/X.md", NoteRefs.fromLink("vault:Notes/X.md"))
        assertNull(NoteRefs.fromLink("https://example.com/x.md"))
        assertNull(NoteRefs.sanitize("../etc/passwd"))
        assertEquals("Mobile-First-Roadmap" to "Roadmap", NoteRefs.wikilink("Mobile-First-Roadmap|Roadmap"))
        assertEquals("Plan" to "Plan#Goals", NoteRefs.wikilink("Plan#Goals"))
        assertEquals("Folder/Note" to "the note", NoteRefs.wikilink("Folder/Note#Part|the note"))
        assertEquals("Note" to "Note", NoteRefs.wikilink(" Note \\| "))
        assertEquals("" to "#Goals", NoteRefs.wikilink("#Goals"))
        assertEquals("Projects › Agent-HQ", NoteRefs.folderTrail("Notebooks/Projects/Agent-HQ/Plan.md"))
    }

    @Test
    fun a_sheet_fence_with_an_info_string_is_one_sheet_block_numbered_in_order() {
        val md = "Intro\n\n```sheet name=\"Stock\" types=\"text,int\"\n| a | b |\n|---|---|\n| 1 | =A2 |\n```\n\nand\n\n```sheet\n| x |\n```\n\n```kotlin extra\nval x = 1\n```\n"
        val b = parseBlocks(md)
        val sheets = b.filterIsInstance<Block.Sheet>()
        assertEquals(2, sheets.size)
        assertEquals(0, sheets[0].index)
        assertEquals(1, sheets[1].index)
        assertEquals("name=\"Stock\" types=\"text,int\"", sheets[0].info)
        assertEquals("| a | b |\n|---|---|\n| 1 | =A2 |", sheets[0].source)
        assertEquals("", sheets[1].info)
        assertEquals(Block.Code("kotlin", "val x = 1", true), b.last())
    }

    @Test
    fun a_tile_fence_is_a_tile_block_numbered_apart_from_the_sheets() {
        val b = parseBlocks("```tile from=\"A1:A3\" fn=sum\n```\n\n```sheet\n| a |\n```\n\n```tile from=\"B1\" fn=max\n```\n")
        val tiles = b.filterIsInstance<Block.Tile>()
        assertEquals(listOf(0, 1), tiles.map { it.index })
        assertEquals(0, b.filterIsInstance<Block.Sheet>().single().index)
    }

    @Test
    fun a_plot_fence_is_a_plot_block_numbered_apart_from_sheets_and_tiles() {
        val b = parseBlocks("```plot type=bar from=\"A1:B3\" x=a y=b\n```\n\n```tile from=\"B1\" fn=sum\n```\n\n```plot type=pie from=\"A1:B3\" x=a y=b\n```\n")
        assertEquals(listOf(0, 1), b.filterIsInstance<Block.Plot>().map { it.index })
        assertEquals(0, b.filterIsInstance<Block.Tile>().single().index)
    }
    @Test fun aStreamedReplyKeepsTheBlocksThatDidNotChange() {
        val first = parseBlocks("First paragraph.\n\nSecond is being wri", streaming = true)
        val next = shareBlocks(first, parseBlocks("First paragraph.\n\nSecond is being written now", streaming = true))
        assertTrue(next[0] === first[0])
        assertEquals(Block.Paragraph("Second is being written now"), next[1])
        assertFalse(next[1] === first[1])
    }

    @Test fun aReparsedReplyThatIsTheSameIsTheSameList() {
        val held = parseBlocks("One.\n\nTwo.", streaming = false)
        assertTrue(shareBlocks(held, parseBlocks("One.\n\nTwo.", streaming = false)) === held)
        assertEquals(3, shareBlocks(held, parseBlocks("One.\n\nTwo.\n\nThree.", streaming = false)).size)
    }
}
