package example.hq.spike.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class MessageSearchWireTest {
    private val body = """
        {"matters":[],"partial":true,"private_hidden":false,"messages":[
          {"message_id":"m1","message_ref":"r1","thread_id":"t1","thread_title":"Main","in_main":true,"role":"user",
           "created_at":"2026-11-03T08:15:00Z","recorded_via":"android",
           "snippet":[{"text":"Pay the school ","match":false},{"text":"bursar","match":true},{"text":" on Monday","match":false}]},
          {"message_id":"m2","message_ref":"r2","thread_id":"t0","thread_title":"School fees","in_main":false,"role":"assistant",
           "created_at":"2025-01-20T10:00:00Z","recorded_via":"web","folded_into":"fold-9",
           "snippet":[{"text":"The bursar replied","match":false}]}
        ]}
    """.trimIndent()

    @Test fun aResultCarriesWhereItIsAndAMarkedSnippet() {
        val found = MessageSearchWire.search(body)
        assertTrue(found.partial)
        assertEquals(listOf("m1", "m2"), found.hits.map { it.messageId })
        val first = found.hits[0]
        assertTrue(first.inMain)
        assertEquals("android", first.recordedVia)
        assertFalse(first.folded)
        assertEquals("Pay the school bursar on Monday", first.text)
        assertEquals(listOf(false, true, false), first.snippet.map { it.matched })
    }

    @Test fun anEarlierChatsMessageSaysItIsFoldedAndNotInMain() {
        val second = MessageSearchWire.search(body).hits[1]
        assertFalse(second.inMain)
        assertTrue(second.folded)
        assertEquals("School fees", second.threadTitle)
    }

    @Test fun anAnswerWithNothingInItIsEmptyNotAnError() {
        val none = MessageSearchWire.search("""{"matters":[],"messages":[],"partial":false}""")
        assertTrue(none.hits.isEmpty())
        assertFalse(none.partial)
    }

    @Test fun aWindowKeepsTheOrderAndSaysWhetherMoreIsBeyondIt() {
        val w = MessageSearchWire.window(
            """{"messages":[{"message_id":"a","role":"user","content":"one"},{"message_id":"b","role":"assistant","content":"two"}],"has_older":true,"has_newer":false}""",
        )
        assertEquals(listOf("a", "b"), w.messages.map { it.id })
        assertTrue(w.hasOlder)
        assertFalse(w.hasNewer)
    }
}
