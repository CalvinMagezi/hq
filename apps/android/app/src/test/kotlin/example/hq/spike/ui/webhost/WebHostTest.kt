package example.hq.spike.ui.webhost

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class WebHostTest {
    @Test fun everyPageIsLoadedWithTheEmbedFlagAndOnlyThePagesTheHostKnows() {
        assertEquals("http://127.0.0.1:5678/settings/spending?embed=1", WebHost.url(WebPage.Usage))
        assertEquals("http://127.0.0.1:5678/tasks?view=board&embed=1", WebHost.url(WebPage.Board))
        assertEquals("http://127.0.0.1:5678/activity?embed=1", WebHost.url(WebPage.Activity))
        assertEquals("http://127.0.0.1:5678/tasks?view=timeline&embed=1", WebHost.url(WebPage.Timeline))
        assertNull(WebPage.fromSlug("home"))
        assertEquals(WebPage.Timeline, WebPage.fromSlug("TimeLine"))
        assertNull(WebPage.fromSlug("settings"))
        assertNull(WebPage.fromSlug(null))
    }

    @Test fun onlyTheLocalHqLoadsInTheHost() {
        assertTrue(WebHost.allows("http://127.0.0.1:5678/usage?embed=1"))
        assertFalse(WebHost.allows("https://127.0.0.1:5678/usage"))
        assertFalse(WebHost.allows("http://127.0.0.1:5679/usage"))
        assertFalse(WebHost.allows("http://127.0.0.1.example.com:5678/"))
        assertFalse(WebHost.allows("http://localhost:5678/"))
        assertFalse(WebHost.allows("http://127.0.0.1:5678@example.com/"))
        assertFalse(WebHost.allows("javascript:alert(1)"))
        assertFalse(WebHost.allows("not a url"))
        assertFalse(WebHost.allows(null))
    }

    @Test fun theRetiredHomeDoesNotLoadAndOpensNotes() {
        assertFalse(WebHost.allows("http://127.0.0.1:5678/vault"))
        assertFalse(WebHost.allows("http://127.0.0.1:5678/vault/Projects"))
        assertTrue(WebHost.allows("http://127.0.0.1:5678/tasks?view=board"))
        assertTrue(WebHost.allows("http://127.0.0.1:5678/vaulted"))
        assertTrue(WebHost.opensNotes("http://127.0.0.1:5678/vault"))
        assertTrue(WebHost.opensNotes("http://127.0.0.1:5678/vault/x"))
        assertFalse(WebHost.opensNotes("http://127.0.0.1:5678/tasks"))
        assertFalse(WebHost.opensNotes("http://127.0.0.1:5679/vault"))
    }

    @Test fun onlyTheGraphHandsNoteAndTaskLinksBackToTheApp() {
        assertTrue(WebHost.opensHere(WebPage.Graph, "hq://notes/Notebooks/Plan.md"))
        assertTrue(WebHost.opensHere(WebPage.Graph, "hq://tasks/abc"))
        assertFalse(WebHost.opensHere(WebPage.Graph, "hq://settings/devices"))
        assertFalse(WebHost.opensHere(WebPage.Graph, "https://example.com/hq://notes/x"))
        assertFalse(WebHost.opensHere(WebPage.Goals, "hq://notes/Notebooks/Plan.md"))
        assertEquals("http://127.0.0.1:5678/graph?embed=1", WebHost.url(WebPage.Graph, "http://127.0.0.1:5678"))
    }

    @Test fun onlyWebAndMailLinksGoToTheBrowser() {
        assertTrue(WebHost.opensInBrowser("https://example.com/a"))
        assertTrue(WebHost.opensInBrowser("mailto:a@example.com"))
        assertFalse(WebHost.opensInBrowser("intent://scan/#Intent;scheme=zxing;end"))
        assertFalse(WebHost.opensInBrowser("file:///data/data/x"))
        assertFalse(WebHost.opensInBrowser("javascript:alert(1)"))
    }

    @Test fun theTokenScriptCannotBeBrokenOutOfWhateverTheTokenHolds() {
        assertEquals("localStorage.setItem('hq-web-token', \"abc-123_\")", WebHost.tokenScript("abc-123_"))
        val nasty = WebHost.jsString("a\"b\\c</script>\n ")
        assertFalse(nasty.contains('\n'))
        assertFalse(nasty.contains("</script>"))
        assertTrue(nasty.startsWith("\"") && nasty.endsWith("\""))
        assertEquals("\"a\\\"b\\\\c\\u003c/script\\u003e\\u000a\\u2028\"", nasty)
    }

    @Test fun onlyTheAuthorizeRequestOnALoopbackAddressIsFinishedHere() {
        val q = "client_id=https%3A%2F%2Fclaude.ai%2Foauth%2Fmcp-oauth-client-metadata&state=a-b&scope=hq+offline_access"
        assertEquals("/oauth/authorize?$q", WebHost.connectEntry(" http://127.0.0.1:5678/oauth/authorize?$q \n"))
        assertEquals("/oauth/authorize", WebHost.connectEntry("http://localhost:9/oauth/authorize"))
        assertNull(WebHost.connectEntry("https://127.0.0.1/oauth/authorize?$q"))
        assertNull(WebHost.connectEntry("http://evil.example.com/oauth/authorize?$q"))
        assertNull(WebHost.connectEntry("http://127.0.0.1:5678/settings?$q"))
        assertNull(WebHost.connectEntry("not a url"))
    }

    @Test fun anotherPhonesHqIsShownWholeOnItsOwnPortAndNothingElseLoads() {
        val hub = "http://127.0.0.1:40123"
        assertEquals("$hub/", WebHost.url(WebPage.Hub, hub))
        assertEquals("$hub/tasks?view=board&embed=1", WebHost.url(WebPage.Board, hub))
        assertTrue(WebHost.allows("$hub/notes", hub))
        // The port that reaches that phone is not this phone's own, and the other way round.
        assertFalse(WebHost.allows("http://127.0.0.1:5678/usage", hub))
        assertFalse(WebHost.allows("$hub/usage"))
        assertFalse(WebHost.allows("http://127.0.0.1:40124/usage", hub))
        assertFalse(WebHost.allows("$hub/vault/x", hub))
        assertTrue(WebHost.opensNotes("$hub/vault", hub))
        assertFalse(WebHost.opensNotes("$hub/notes", hub))
    }

    @Test fun onlyTheMirroredHqsOwnPageCanAskToLeaveIt() {
        val hub = "http://127.0.0.1:5678"
        assertTrue(WebHost.leavesMirror("$hub/__hq/own", hub))
        assertFalse(WebHost.leavesMirror("$hub/settings", hub))
        assertFalse(WebHost.leavesMirror("http://127.0.0.1:9999/__hq/own", hub))
        assertFalse(WebHost.leavesMirror("https://example.com/__hq/own", hub))
        assertFalse(WebHost.leavesMirror(null, hub))
    }

    @Test fun onlyTheMirroredHqsOwnPageCanAskForATalk() {
        val hub = "http://127.0.0.1:5678"
        assertTrue(WebHost.asksTalk("$hub/__hq/talk", hub))
        assertFalse(WebHost.asksTalk("$hub/__hq/own", hub))
        assertFalse(WebHost.asksTalk("https://example.com/__hq/talk", hub))
        assertFalse(WebHost.asksTalk(null, hub))
        // The page offers the talk only to an app that says it can hold one.
        assertTrue("hq-mirror-talk" in WebHost.MIRROR_SCRIPT)
    }
}
