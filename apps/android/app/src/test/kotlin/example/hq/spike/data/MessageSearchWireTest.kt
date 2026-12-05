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

    private val withTopics = """
        {"matters":[],"messages":[
          {"message_id":"m1","thread_id":"main","in_main":true,"role":"user","created_at":"2026-11-12T13:58:00Z","topic":{"id":"tp1","tag":"portfolio-launch","name":"Portfolio launch"},
           "snippet":[{"text":"merge","match":true}]},
          {"message_id":"m2","thread_id":"main","in_main":true,"role":"user","created_at":"2026-11-13T08:00:00Z","snippet":[{"text":"merge","match":true}]}
        ],
        "topics":[
          {"topic":{"id":"tp1","tag":"portfolio-launch","name":"Portfolio launch"},"state":"settled","message_count":52,"match_count":4,"last_activity_at":"2026-11-18T09:00:00Z","settled_at":"2026-11-19T10:00:00Z"},
          {"topic":{"id":"tp2","tag":"taxes","name":"Taxes"},"state":"open","message_count":6,"match_count":0,"last_activity_at":"2026-12-04T09:00:00Z"},
          {"state":"open"}
        ]}
    """.trimIndent()

    @Test fun aMessageFiledInATopicSaysWhichOneAndALooseOneDoesNot() {
        val hits = MessageSearchWire.search(withTopics).hits
        assertEquals("portfolio-launch", hits[0].topic?.tag)
        assertEquals(null, hits[1].topic)
    }

    @Test fun topicsFoundCarryTheirStateCountsAndWhenTheySettled() {
        val topics = MessageSearchWire.search(withTopics).topics
        assertEquals(listOf("tp1", "tp2"), topics.map { it.topic.id })
        assertTrue(topics[0].settled)
        assertEquals(52, topics[0].messageCount)
        assertEquals(4, topics[0].matches)
        assertEquals("2026-11-19T10:00:00Z", topics[0].settledAt)
        assertFalse(topics[1].settled)
        assertEquals(null, topics[1].settledAt)
    }

    @Test fun anAnswerFromAnHqWithoutTopicsHasNone() {
        assertEquals(emptyList<TopicHit>(), MessageSearchWire.search(body).topics)
    }
}
