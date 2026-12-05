package example.hq.spike.data

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TopicsWireTest {
    private val msg = """{"message_id":"m1","thread_id":"main","role":"user","content":"hello","created_at":"2026-12-04T10:00:00Z"}"""

    @Test fun readsEveryItemKindOfAMixedList() {
        val v = TopicsWire.view(
            """{"view":"topics","rev":7,"older":"c-old","newer":null,"items":[
              {"kind":"message","item_id":"i1","message":$msg,"topic":{"id":"tp1","tag":"rent","name":"Rent"}},
              {"kind":"card","item_id":"i2","topic":{"id":"tp1","tag":"rent","name":"Rent"},"fold_id":"f1","count":12,"first_message_id":"m2","last_message_id":"m13",
               "stretches":2,"line":"Landlord replied","needs_owner":true,"running":false,"folded_at":"2026-12-04T11:00:00Z","last_activity_at":"2026-12-04T10:55:00Z","first_at":"2026-12-04T09:00:00Z","undo_event":31},
              {"kind":"marker","item_id":"i3","topic":{"id":"tp1","tag":"rent","name":"Rent"},"fold_id":"f0","count":4,"first_message_id":"a","last_message_id":"b","at":"2026-12-03T09:00:00Z","first_at":"2026-12-03T08:00:00Z"},
              {"kind":"tag_header","item_id":"i4","topic":{"id":"tp2","tag":"taxes","name":"Taxes"},"at":"2026-11-01T09:00:00Z"},
              {"kind":"group","item_id":"i5","count":5,"topics":[{"id":"a","tag":"x","name":"X"},{"id":"b","tag":"y","name":"Y"}],"fold_ids":["f2","f3"],"first_at":"2026-11-01T00:00:00Z","last_at":"2026-11-02T00:00:00Z"}
            ]}""",
        )
        assertFalse(v.flat)
        assertEquals(7L, v.rev)
        assertEquals("c-old", v.older)
        assertNull(v.newer)
        assertEquals(5, v.items.size)
        val msgItem = v.items[0] as TopicItem.Msg
        assertEquals("m1", msgItem.message.id)
        assertEquals("rent", msgItem.topic?.tag)
        val card = v.items[1] as TopicItem.Card
        assertEquals(12, card.count)
        assertEquals("Landlord replied", card.line)
        assertTrue(card.needsOwner)
        assertFalse(card.running)
        assertEquals("f1", card.foldId)
        assertEquals("2026-12-04T09:00:00Z", card.firstAt)
        assertEquals(31L, card.undoEvent)
        val marker = v.items[2] as TopicItem.Marker
        assertEquals("f0", marker.foldId)
        assertEquals("2026-12-03T08:00:00Z", marker.firstAt)
        assertEquals("2026-12-03T09:00:00Z", marker.at)
        assertEquals("taxes", (v.items[3] as TopicItem.TagHeader).topic.tag)
        val group = v.items[4] as TopicItem.Group
        assertEquals(5, group.count)
        assertEquals(listOf("f2", "f3"), group.foldIds)
        assertEquals(2, group.topics.size)
        assertEquals(listOf("m1"), v.messages.map { it.id })
    }

    @Test fun aTagHeaderCarriesTheTopicSizeAndWhenItSettled() {
        val v = TopicsWire.view(
            """{"view":"topics","rev":1,"items":[
              {"kind":"tag_header","item_id":"i4","topic":{"id":"tp2","tag":"taxes","name":"Taxes"},"at":"2026-11-01T09:00:00Z","message_count":52,"settled_at":"2026-11-19T10:00:00Z"},
              {"kind":"tag_header","item_id":"i5","topic":{"id":"tp2","tag":"taxes","name":"Taxes"},"at":"2026-11-01T09:00:00Z"}
            ]}""",
        )
        val first = v.items[0] as TopicItem.TagHeader
        assertEquals(52, first.messageCount)
        assertEquals("2026-11-19T10:00:00Z", first.settledAt)
        val bare = v.items[1] as TopicItem.TagHeader
        assertEquals(0, bare.messageCount)
        assertNull(bare.settledAt)
    }

    @Test fun aFoldOfferAndTheTopicsAReplyDrewOnAreReadFromMeta() {
        val m = StoredMessage.from(
            JSONObject(
                """{"message_id":"m9","thread_id":"main","role":"assistant","content":"Sure","created_at":"2026-12-05T10:00:00Z",
                  "meta":{"fold_offer":{"name":" Supplier quote ","message_ids":["a","b"]},"from_topics":[{"id":"t1","tag":"rent","name":"Rent"},{"nope":1}]}}""",
            ),
        )
        assertEquals(FoldOffer("Supplier quote", listOf("a", "b")), m.workMeta.foldOffer)
        assertEquals(listOf("t1"), m.workMeta.fromTopics.map { it.id })
    }

    @Test fun anOfferWithNoNameOrNoMessagesIsNotAnOffer() {
        assertNull(FoldOffer.from(JSONObject("""{"name":"","message_ids":["a"]}""")))
        assertNull(FoldOffer.from(JSONObject("""{"name":"X","message_ids":[]}""")))
        assertNull(FoldOffer.from(JSONObject("""{"name":"${"x".repeat(81)}","message_ids":["a"]}""")))
        assertNull(FoldOffer.from(null))
    }

    @Test fun aKindThisAppDoesNotKnowIsSkippedAndTheRestStays() {
        val v = TopicsWire.view(
            """{"view":"topics","rev":1,"items":[
              {"kind":"hologram","item_id":"x"},
              {"kind":"message","item_id":"i1","message":$msg},
              {"kind":"card","item_id":"i2"},
              {"kind":"message","message":$msg},
              "not an object"
            ]}""",
        )
        assertEquals(listOf("i1"), v.items.map { it.itemId })
    }

    @Test fun aPlainFlatAnswerIsFlat() {
        val v = TopicsWire.view("""{"items":[{"kind":"message","item_id":"i1","message":$msg}],"older":null}""")
        assertTrue(v.flat)
        assertEquals(1, v.items.size)
        assertNull((v.items[0] as TopicItem.Msg).topic)
    }

    @Test fun aBlankCardLineReadsAsNone() {
        val v = TopicsWire.view("""{"view":"topics","items":[{"kind":"card","item_id":"i","topic":{"id":"t","tag":"a","name":"A"},"line":"  "}]}""")
        assertNull((v.items[0] as TopicItem.Card).line)
    }

    @Test fun aCardWithoutFirstAtOrUndoEventStillReads() {
        val v = TopicsWire.view("""{"view":"topics","items":[{"kind":"card","item_id":"i","topic":{"id":"t","tag":"a","name":"A"},"undo_event":null}]}""")
        val c = v.items[0] as TopicItem.Card
        assertEquals("", c.firstAt)
        assertNull(c.undoEvent)
    }

    @Test fun configReadsTheSwitchAndTheDefaults() {
        val c = TopicsWire.config("""{"contract":1,"enabled":true,"fold_after_minutes":45,"settle_after_days":10}""")
        assertEquals(TopicsConfig(1, true, 45, 10), c)
        assertEquals(TopicsConfig(0, false, 60, 7), TopicsWire.config("{}"))
    }

    @Test fun placementOfALooseAndAFoldedMessage() {
        assertEquals(Placement(null, null, false), TopicsWire.placement("""{"topic":null,"fold_id":null,"settled":false}"""))
        val p = TopicsWire.placement("""{"topic":{"id":"tp1","tag":"rent","name":"Rent"},"fold_id":"f1","settled":true}""")
        assertEquals(Placement(TopicRef("tp1", "rent", "Rent"), "f1", true), p)
    }

    @Test fun topicPageReadsLinksAndLeavesTheSummaryEmptyUntilTheServerBuildsOne() {
        val d = TopicsWire.detail(
            """{"topic":{"id":"tp1","tag":"rent","name":"Rent","state":"settled","kept_open":false,"initiative_id":"in1","created_at":"c","last_activity_at":"l","settled_at":"s","message_count":30,"folded":true,"needs_owner":false,"running":true},
              "stretches":3,"tasks":[{"id":"t1","display_id":"T-4","title":"Pay","status":"open"}],"sessions":[{"id":"s1","name":"helper","state":"running"}],
              "pull_requests":["https://example.com/pr/1"],"related":[{"topic":{"id":"tp9","tag":"lease","name":"Lease"},"kind":"same_task","score":0.5}],"summary":""}""",
        )!!
        assertEquals(TopicState.Settled, d.topic.state)
        assertEquals("s", d.topic.settledAt)
        assertEquals("in1", d.topic.initiativeId)
        assertEquals(30, d.topic.messageCount)
        assertTrue(d.topic.running)
        assertEquals(3, d.stretches)
        assertEquals("T-4", d.tasks[0].displayId)
        assertEquals("helper", d.sessions[0].name)
        assertEquals(listOf("https://example.com/pr/1"), d.pullRequests)
        assertEquals("lease", d.related[0].topic.tag)
        assertNull(d.summary)
        assertNull(TopicsWire.detail("""{"topic":null}"""))
    }

    @Test fun anActionAnswerCarriesTheUndoEventAndTheChangedTopics() {
        val r = TopicsWire.action(JSONObject("""{"rev":9,"undo_event":42,"fold_id":"f1","topics":[{"id":"tp1","tag":"rent","name":"Rent","state":"open"}]}"""))
        assertEquals(9L, r.rev)
        assertEquals(42L, r.undoEvent)
        assertEquals("f1", r.foldId)
        assertEquals("rent", r.topics[0].tag)
        val none = TopicsWire.action(JSONObject("""{"rev":10,"undo_event":null,"topics":[]}"""))
        assertNull(none.undoEvent)
        assertNull(none.foldId)
    }

    @Test fun editImpactCountsDroppedMessages() {
        val e = TopicsWire.editImpact("""{"messages":3,"topics":[{"id":"tp1","tag":"rent","name":"Rent"}]}""")
        assertEquals(EditImpact(3, listOf(TopicRef("tp1", "rent", "Rent"))), e)
    }

    @Test fun targetsSerializeTheWayTheContractSays() {
        assertEquals("loose", TopicTarget.Loose.toJson())
        assertEquals("""{"topic":{"id":"tp1"}}""", TopicTarget.Existing("tp1").toJson().toString())
        assertEquals("""{"new":{"name":"Rent"}}""", TopicTarget.Named("Rent").toJson().toString())
    }

    @Test fun errorCodesMapAndUnknownOnesDoNot() {
        assertEquals(TopicError.Changed, TopicError.of("changed"))
        assertEquals(TopicError.OwnerOnly, TopicError.of("owner_only"))
        assertNull(TopicError.of("something_new"))
        assertNull(TopicError.of(null as String?))
    }

    @Test fun aSyncFrameParsesFromTheSocket() {
        val e = ChatEvent.parse("""{"type":"topics:sync","thread_id":"main","rev":12,"topic_ids":["a","b"]}""")
        assertEquals(ChatEvent.TopicsSync("main", 12, listOf("a", "b")), e)
        assertEquals(TopicsSyncFrame("main", 12, listOf("a", "b")), TopicsWire.sync("main", JSONObject("""{"rev":12,"topic_ids":["a","b"]}""")))
    }
}
