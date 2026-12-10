package example.hq.spike.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

/** The list a build carries (`/whats-new.json`), checked the same way the web app checks it. */
class WhatsNewTest {
    private val file = """{"schema":1,"build":30,"version":"0.9.1-main.30","date":"2026-12-09","releases":[
        {"build":30,"tag":"v0.9.1-main.30","date":"2026-12-09","entries":[{"area":"hq","text":"Database fix"},{"area":"phone","text":"Search keeps its place","pr":8}]},
        {"build":25,"date":"2026-12-08","entries":[]},
        {"build":20,"date":"2026-12-08","entries":[{"area":"desktop","text":"Sidebar keeps its place"},{"area":"phone","text":"search keeps its place"},{"area":"tv","text":"x"},{"area":"hq","text":"   "}]},
        {"build":10,"date":"2026-12-07","entries":[{"area":"engine","text":"Old"}]}]}"""
    private val doc = WhatsNewDoc.parse(file)!!

    @Test fun readsGoodLinesAndLeavesBadOnesOut() {
        assertEquals(30, doc.build)
        assertEquals(listOf(30, 25, 20, 10), doc.releases.map { it.build })
        assertEquals(listOf("Sidebar keeps its place", "search keeps its place"), doc.releases[2].lines.map { it.text })
    }

    @Test fun refusesAnythingThatIsNotTheFile() {
        assertNull(WhatsNewDoc.parse("<!doctype html><html></html>"))
        assertNull(WhatsNewDoc.parse("""{"schema":2,"build":1,"releases":[]}"""))
        assertNull(WhatsNewDoc.parse("""{"schema":1,"releases":[]}"""))
        assertNotNull(WhatsNewDoc.parse("""{"schema":1,"build":1,"releases":[]}"""))
    }

    @Test fun cutsAVeryLongLine() {
        val long = WhatsNewDoc.parse("""{"schema":1,"build":1,"releases":[{"build":1,"entries":[{"area":"hq","text":"${"a".repeat(1000)}"}]}]}""")!!
        assertEquals(240, long.releases[0].lines[0].text.length)
    }

    @Test fun anUpdateShowsOnlyWhatIsNewerAndRecordsNothingYet() {
        val open = doc.onOpen(10)
        assertEquals(listOf(30, 20), open.show.map { it.build })
        assertNull(open.record)
        assertEquals(emptyList<WhatsNewRelease>(), doc.onOpen(30).show)
    }

    @Test fun theFirstRunRecordsTheBuildAndShowsNothing() {
        val open = doc.onOpen(null)
        assertEquals(emptyList<WhatsNewRelease>(), open.show)
        assertEquals(30, open.record)
    }

    @Test fun aRolledBackHqRecordsTheOlderBuildSoTheNextUpdateShowsAgain() {
        val open = doc.onOpen(40)
        assertEquals(emptyList<WhatsNewRelease>(), open.show)
        assertEquals(30, open.record)
    }

    @Test fun linesGroupByAreaInAFixedOrderAndARepeatedLineIsSaidOnce() {
        val groups = WhatsNewDoc.byArea(doc.onOpen(10).show)
        assertEquals(listOf("phone", "desktop", "hq"), groups.map { it.first })
        assertEquals(listOf("Search keeps its place"), groups[0].second)
    }

    @Test fun thePopupKeepsAFewLinesAndCountsTheRest() {
        val (kept, left) = WhatsNewDoc.limit(listOf("phone" to listOf("a", "b", "c"), "hq" to listOf("d")), 2)
        assertEquals(listOf("phone" to listOf("a", "b")), kept)
        assertEquals(2, left)
    }
}
