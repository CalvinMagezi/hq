package example.hq.spike.ui.settings

import example.hq.spike.R
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class MemoryFactsTest {
    private val answer = JSONObject(
        """
        {"items":[
          {"id":12,"summary":"Acme Feeds delivers on Thursdays","created_at":"2026-11-24T08:00:00+00:00","status":"active","origin":"owner","pinned":true,"used":3},
          {"id":8,"summary":"Shop closes at 6pm","created_at":"2026-10-18T08:00:00+00:00","status":"review","origin":"unknown_channel","pinned":false,"used":0}
        ],
        "counts":{"total":2,"active":1,"review":1,"out_of_date":0,"archived":0},
        "recall":"shadow"}
        """.trimIndent(),
    )

    @Test fun aDayReadsAsADayAndAnythingElseAsItCame() {
        val was = java.util.Locale.getDefault()
        java.util.Locale.setDefault(java.util.Locale.ENGLISH)
        try {
            assertEquals("Nov 24, 2026", MemoryFacts.dayWords("2026-11-24"))
            assertEquals("", MemoryFacts.dayWords(""))
        } finally { java.util.Locale.setDefault(was) }
    }

    @Test fun theListReadsEachNoteAndTheCounts() {
        val list = MemoryFacts.parse(answer)
        assertEquals(listOf(12L, 8L), list.notes.map { it.id })
        assertEquals("2026-11-24", list.notes.first().day)
        assertTrue(list.notes.first().pinned)
        assertEquals(3, list.notes.first().used)
        assertEquals(MemoryCounts(total = 2, active = 1, review = 1, outdated = 0, archived = 0), list.counts)
        assertEquals("shadow", list.recall)
    }

    @Test fun anAnswerWithNothingInItReadsAsEmptyNotAsAFailure() {
        val list = MemoryFacts.parse(JSONObject())
        assertTrue(list.notes.isEmpty())
        assertEquals(0, list.counts.total)
    }

    @Test fun aHeldBackOrSharedNoteOffersKeepAndAnOldOneOffersUseAgain() {
        val live = MemoryNote(1, "a", "2026-11-01", false, "active", "owner", 0)
        assertFalse(MemoryFacts.heldBack(live))
        assertEquals(R.string.memory_mark_outdated to "outdated", MemoryFacts.standing(live))
        assertEquals(R.string.memory_keep to "active", MemoryFacts.standing(live.copy(status = "review")))
        assertEquals(R.string.memory_keep to "active", MemoryFacts.standing(live.copy(origin = "unknown_channel")))
        assertEquals(R.string.memory_use_again to "active", MemoryFacts.standing(live.copy(status = "archived")))
        assertEquals(R.string.memory_use_again to "active", MemoryFacts.standing(live.copy(status = "superseded")))
    }

    @Test fun aNoteHQTreatsDifferentlySaysWhyAndAnOrdinaryOneSaysNothing() {
        val live = MemoryNote(1, "a", "2026-11-01", false, "active", "owner", 0)
        assertEquals(null, MemoryFacts.hintFor(live))
        assertEquals(R.string.memory_hint_shared, MemoryFacts.hintFor(live.copy(origin = "unknown_channel")))
        assertEquals(R.string.memory_hint_review, MemoryFacts.hintFor(live.copy(status = "review")))
        assertEquals(R.string.memory_hint_archived, MemoryFacts.hintFor(live.copy(status = "archived")))
    }

    @Test fun theListAddressCarriesTheSearchOnlyWhenSomethingWasTyped() {
        assertEquals("/api/memory?limit=50", MemoryFacts.listPath(""))
        assertEquals("/api/memory?limit=50", MemoryFacts.listPath("   "))
        assertEquals("/api/memory?limit=50&q=feed+truck", MemoryFacts.listPath(" feed truck "))
        assertEquals("/api/memory?limit=50&q=a%26b%3Dc", MemoryFacts.listPath("a&b=c"))
    }

    @Test fun anEditIsSavedOnlyWhenItSaysSomethingNewAndFits() {
        assertTrue(MemoryFacts.canSave("Feed truck comes on Fridays", "Feed truck comes on Thursdays"))
        assertFalse(MemoryFacts.canSave("   ", "Feed truck comes on Thursdays"))
        assertFalse(MemoryFacts.canSave(" Feed truck comes on Thursdays ", "Feed truck comes on Thursdays"))
        assertFalse(MemoryFacts.canSave("x".repeat(MemoryFacts.MAX_NOTE_CHARS + 1), "old"))
        assertTrue(MemoryFacts.canSave("x".repeat(MemoryFacts.MAX_NOTE_CHARS), "old"))
    }

    @Test fun aSwitchIsShownOnlyWhenHqAnswersForIt() {
        val prefs = JSONObject("""{"memory.learning":false,"memory.consolidation":true}""")
        assertEquals(false, MemoryFacts.pref(prefs, "memory.learning", true))
        assertEquals(true, MemoryFacts.pref(prefs, "memory.consolidation", false))
        // An HQ from before the switch, or one that could not be asked, hides the row instead of guessing.
        assertEquals(null, MemoryFacts.pref(JSONObject("""{"memory.learning":true}"""), "memory.consolidation", false))
        assertEquals(null, MemoryFacts.pref(null, "memory.learning", true))
    }
}
