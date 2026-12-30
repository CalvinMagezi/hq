package example.hq.spike.ui.pairing

import example.hq.spike.ui.shell.Links
import example.hq.spike.ui.webhost.WebHost
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class MirrorAskTest {
    @After fun forget() = MirrorAsk.clear()

    private fun path(link: String) = MirrorAsk.pathOf(Links.parse(link)!!)

    @Test fun aLinkLandsOnTheSamePlaceInTheWebApp() {
        assertEquals("/chat", path("hq://chat"))
        assertEquals("/chat?compose=1", path("hq://chat?compose=1"))
        assertEquals("/chat/t-1", path("hq://chat/t-1"))
        assertEquals("/inbox", path("hq://inbox"))
        assertEquals("/tasks/HQ-7", path("hq://tasks/HQ-7"))
        assertEquals("/tasks/away", path("hq://tasks/away"))
        assertEquals("/helpers/s2", path("hq://helpers/s2"))
        assertEquals("/notes/Notebooks/Inbox/A%20plan%20%23%201.md", path(Links.noteLink("Notebooks/Inbox/A plan # 1.md")))
    }

    @Test fun askingAgainGoesThereAgainAndWordsAreHandedOnce() {
        MirrorAsk.open("/chat", "water the plants")
        val first = MirrorAsk.ask!!
        MirrorAsk.handed(first.turn)
        assertNull(MirrorAsk.ask!!.words)
        MirrorAsk.open("/chat", "and the beans")
        assertTrue(MirrorAsk.ask!!.turn > first.turn)
        // A late word about the earlier ask leaves the newer one alone.
        MirrorAsk.handed(first.turn)
        assertEquals("and the beans", MirrorAsk.ask!!.words)
    }

    @Test fun wordsCannotBreakOutOfTheScriptThatCarriesThem() {
        val script = WebHost.wordsScript("'); alert(1) //\n</script>\"")
        assertEquals("sessionStorage.setItem('hq-mirror-words', \"'); alert(1) //\\u000a\\u003c/script\\u003e\\\"\")", script)
    }
}
