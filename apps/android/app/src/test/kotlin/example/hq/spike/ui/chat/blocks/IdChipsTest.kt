package example.hq.spike.ui.chat.blocks

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class IdChipsTest {
    private val ses = "hs-claude-1a2b3c4d5e"
    private val uuid = "0b6f3c1e-7a42-4d0e-9c1b-2f8e5d6a7b90"

    @Test fun aSessionIdBecomesTheToolAndTheLastFourCharacters() {
        assertEquals("claude …4d5e", IdChips.short(ses))
    }

    @Test fun aTaskUuidBecomesItsTail() {
        assertEquals("…7b90", IdChips.short(uuid))
    }

    @Test fun aPrefixedIdBecomesItsTail() {
        assertEquals("…ab12", IdChips.short("tsk_9fe0ab12"))
    }

    @Test fun plainTextIsCutAroundItsIds() {
        val parts = IdChips.split("Sent to $ses and $uuid.")
        val flat = parts.map { if (it is IdChips.Part.Words) it.text else (it as IdChips.Part.Id).full }
        assertEquals(listOf("Sent to ", ses, " and ", uuid, "."), flat)
    }

    @Test fun wordsThatOnlyLookALittleLikeIdsStayWords() {
        assertEquals(listOf<IdChips.Part>(IdChips.Part.Words("the hs-t5 pane and abc-def")), IdChips.split("the hs-t5 pane and abc-def"))
    }

    @Test fun textWithNoIdIsOnePieceAndEmptyTextIsNone() {
        assertEquals(1, IdChips.split("hello").size)
        assertTrue(IdChips.split("").isEmpty())
    }
}
