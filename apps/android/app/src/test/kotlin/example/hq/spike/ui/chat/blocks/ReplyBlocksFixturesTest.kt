package example.hq.spike.ui.chat.blocks

import java.io.File
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/**
 * The replies in crates/hq-web/tests/fixtures/reply_blocks.json, split by the phone's parser and written down
 * in the shape the web's test writes (replyBlocks.test.ts), so the two apps cannot drift apart unnoticed.
 */
@RunWith(RobolectricTestRunner::class)
class ReplyBlocksFixturesTest {
    private val fixtures = JSONObject(File("../../../crates/hq-web/tests/fixtures/reply_blocks.json").readText())

    private fun words(s: String) = s.replace(Regex("\\s+"), " ").trim()

    private fun written(b: Block): JSONArray = JSONArray().apply {
        when (b) {
            is Block.Paragraph -> put("p").put(words(b.text))
            is Block.Heading -> put("h").put(b.level).put(words(b.text))
            is Block.Quote -> put("quote").put(words(b.text))
            is Block.Items -> put("list").put(JSONArray(b.items.map { item ->
                val mark = item.checked?.let { if (it) "[x]" else "[ ]" } ?: item.number?.toString() ?: "•"
                JSONArray().put(item.depth).put(mark).put(words(item.text))
            }))
            is Block.Code -> put("code").put(b.lang).put(b.text)
            is Block.ChartBlock -> put("chart").put(b.result is ChartParse.Ok)
            is Block.Table -> put("table").put(JSONArray(b.headers.map(::words))).put(JSONArray(b.aligns.map { it.name.lowercase() }))
                .put(JSONArray(b.rows.map { row -> JSONArray(row.map(::words)) }))
            is Block.Image -> put("image").put(b.alt)
            else -> put(b.javaClass.simpleName)
        }
    }

    @Test fun everyReplySplitsAsOnTheWeb() {
        val replies = fixtures.getJSONArray("replies")
        for (i in 0 until replies.length()) {
            val reply = replies.getJSONObject(i)
            val got = JSONArray(parseBlocks(reply.getString("markdown")).map(::written))
            // Both sides through the same parser, so the text of each is comparable.
            assertEquals(reply.getString("name"), reply.getJSONArray("blocks").toString(), got.toString())
        }
    }

    @Test fun theSameBacktickedWordsAreNotes() {
        val cases = fixtures.getJSONArray("noteRefs")
        for (i in 0 until cases.length()) {
            val case = cases.getJSONArray(i)
            val code = case.getString(0)
            assertEquals(code, if (case.isNull(1)) null else case.getString(1), NoteRefs.fromCode(code))
        }
    }
}
