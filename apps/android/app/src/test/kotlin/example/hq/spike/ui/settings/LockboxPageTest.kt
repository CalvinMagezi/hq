package example.hq.spike.ui.settings

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import example.hq.spike.data.GoogleSignIn
import example.hq.spike.data.LockboxAccess
import example.hq.spike.data.LockboxImported
import example.hq.spike.data.KnownTool
import example.hq.spike.data.LockboxItem
import example.hq.spike.data.LockboxPermission
import example.hq.spike.data.LockboxState
import example.hq.spike.data.LockboxUse
import example.hq.spike.data.NewLockboxKey
import example.hq.spike.data.ToolSignIn
import example.hq.spike.ui.secrets.SecretEntryWindow
import example.hq.spike.ui.theme.HqTheme
import java.time.Instant
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** The Lockbox page: what is in it, putting one in, taking permission back, and shutting it. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h2000dp-xxhdpi")
class LockboxPageTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @org.junit.Before fun english() = java.util.Locale.setDefault(java.util.Locale.ENGLISH)

    private val now = Instant.parse("2026-12-24T12:00:00Z")
    private val box = LockboxState(
        items = listOf(LockboxItem("notes", "Notes, work", listOf("api.example.com"), true)), shut = false, trouble = null,
        permissions = listOf(LockboxPermission(JSONObject().put("agent", "Claude"), "Claude", "notes", LockboxAccess.Look)),
        uses = listOf(LockboxUse(now.epochSecond - 300, "HQ", "notes", "GET api.example.com", ok = false)),
    )
    private val done = mutableListOf<String>()
    private var added: NewLockboxKey? = null
    private var signIn: GoogleSignIn? = null
    private var tool: ToolSignIn? = null
    private var toolStep = ToolStep.SignIn

    private fun show(b: LockboxState? = box, unread: Boolean = false, error: String? = null) {
        val actions = LockboxActions(
            onAdd = { added = it; true }, onRemove = { done += "remove $it" }, onSwitch = { n, on -> done += "$n $on" },
            onShut = { done += "shut $it" }, onTakeBack = { done += "back ${it.whoName}" }, onRetry = { done += "retry" },
            onGoogle = { signIn = it; true }, onFinishGoogle = { done += it; true }, onImport = { done += "import" },
            onTool = { tool = it; toolStep }, onFinishTool = { done += it; true },
        )
        rule.setContent { HqTheme { LockboxContent(b, unread, busy = false, error = error, actions = actions, now = now) } }
    }

    private fun tap(text: String) = rule.onNodeWithText(text).performScrollTo().performClick()

    @Test fun aKeySaysWhereItGoesWhoMayUseItAndWhatDid() {
        show()
        rule.onNodeWithText("Sent only to api.example.com").assertIsDisplayed()
        rule.onNodeWithText("May read with Notes, work").performScrollTo().assertIsDisplayed()
        rule.onNodeWithText("HQ \u00b7 GET api.example.com \u00b7 refused \u00b7 5 min ago").performScrollTo().assertIsDisplayed()
        tap("Revoke")
        tap("Turn off")
        tap("Shut the Lockbox")
        assertEquals(listOf("back Claude", "notes false", "shut true"), done)
    }

    @Test fun websiteLoginsSayWhoseTheyAreAndALongListIsSearched() {
        val logins = (1..12).map { LockboxItem("shop_$it", "shop$it.example.com", listOf("shop$it.example.com"), on = false, login = true, account = "sam$it@example.com") }
        show(box.copy(items = box.items + logins, imported = LockboxImported(12, 0, 1, 3)))
        rule.onNodeWithText("12 added, 0 updated, 1 already here, 3 left out.").performScrollTo().assertIsDisplayed()
        rule.onNodeWithText("4 more. Search to find one.").performScrollTo().assertIsDisplayed()
        rule.onNodeWithText("sam12@example.com").assertDoesNotExist()
        rule.onNodeWithTag("lockbox-find").performScrollTo().performTextInput("SAM12")
        rule.onNodeWithText("Typed only on shop12.example.com").performScrollTo().assertIsDisplayed()
        tap("Turn on")
        tap("Bring in from a password manager")
        assertEquals(listOf("shop_12 true", "import"), done)
    }

    @Test fun aWebsiteLoginIsNamedTheWayTheBrowserToolTakes() {
        assertEquals("my_shop", LockboxFacts.nameFrom("My shop", LockboxSend.Typed))
        assertEquals("site_9gag", LockboxFacts.nameFrom("9gag", LockboxSend.Typed))
        assertEquals("my-shop", LockboxFacts.nameFrom("My shop", LockboxSend.Bearer))
    }

    @Test fun removingAsksOnceMore() {
        show()
        tap("Remove")
        assertTrue(done.isEmpty())
        tap("Remove for good")
        assertEquals(listOf("remove notes"), done)
    }

    @Test fun aShutLockboxOffersToOpen() {
        show(box.copy(shut = true, trouble = "x"))
        rule.onNodeWithText("The Lockbox is shut").assertIsDisplayed()
        tap("Open the Lockbox")
        assertEquals(listOf("shut false"), done)
    }

    @Test fun aFailedReadSaysSoAndNeverSaysEmpty() {
        show(null, unread = true)
        rule.onNodeWithText("Your Lockbox could not be loaded").assertIsDisplayed()
        tap("Try again")
        assertEquals(listOf("retry"), done)
    }

    @Test fun aTypedKeyGoesOutOnceAndTheWindowIsSecureWhileItIsThere() {
        show(box.copy(items = emptyList(), permissions = emptyList(), uses = emptyList()))
        rule.onNodeWithTag("lockbox-add").performScrollTo().performClick()
        rule.onNodeWithTag("lockbox-save").performScrollTo().assertIsNotEnabled()
        assertFalse(SecretEntryWindow.held(rule.activity.window))
        rule.onNodeWithTag("lockbox-key").performScrollTo().performTextInput("sk-test")
        rule.waitForIdle()
        assertTrue(SecretEntryWindow.held(rule.activity.window))
        rule.onNodeWithTag("lockbox-label").performScrollTo().performTextInput("Notes, work")
        rule.onNodeWithTag("lockbox-sites").performScrollTo().performTextInput("api.example.com")
        rule.onNodeWithTag("lockbox-save").performScrollTo().assertIsEnabled().performClick()
        rule.waitForIdle()
        val key = added!!
        assertEquals("notes-work", key.name)
        assertEquals("bearer", key.sendAs)
        assertEquals(mapOf("key" to "sk-test"), key.values)
        assertFalse(key.replace)
        assertFalse(SecretEntryWindow.held(rule.activity.window))
    }

    @Test fun googleOpensInTheBrowserAndIsFinishedByItsAddress() {
        show(box.copy(items = emptyList(), permissions = emptyList(), uses = emptyList()))
        rule.onNodeWithTag("lockbox-google").performScrollTo().performClick()
        rule.onNodeWithTag("google-go").performScrollTo().assertIsNotEnabled()
        rule.onNodeWithTag("google-client").performScrollTo().performTextInput("1-a.apps.googleusercontent.com")
        rule.waitForIdle()
        assertTrue(SecretEntryWindow.held(rule.activity.window))
        rule.onNodeWithTag("google-go").assertIsNotEnabled()
        rule.onNodeWithTag("google-secret").performScrollTo().performTextInput("s")
        tap("Read only")
        rule.onNodeWithTag("google-go").performScrollTo().assertIsEnabled().performClick()
        rule.waitForIdle()
        assertEquals(listOf("", "1-a.apps.googleusercontent.com", "s", false), signIn!!.run { listOf(again, clientId, clientSecret, maySave) })
        assertFalse(SecretEntryWindow.held(rule.activity.window))
        rule.onNodeWithTag("google-address").performScrollTo().performTextInput("http://127.0.0.1/x")
        rule.onNodeWithTag("google-go").performScrollTo().performClick()
        rule.waitForIdle()
        assertEquals(listOf("http://127.0.0.1/x"), done)
        rule.onNodeWithTag("google-form").assertDoesNotExist()
    }

    @Test fun aKnownToolIsConnectedWithNothingTyped() {
        show(box.copy(items = emptyList(), knownTools = listOf(KnownTool("Notion", "https://mcp.example.com/mcp"))))
        rule.onNodeWithTag("lockbox-tool").performScrollTo().performClick()
        rule.onNodeWithTag("tool-go").performScrollTo().assertIsNotEnabled()
        tap("Notion")
        rule.onNodeWithTag("tool-go").performScrollTo().assertIsEnabled().performClick()
        rule.waitForIdle()
        assertEquals(listOf("", "Notion", "https://mcp.example.com/mcp", "", "", true), tool!!.run { listOf(again, label, url, clientId, clientSecret, onItsOwn) })
        rule.onNodeWithTag("tool-address").performScrollTo().performTextInput("http://127.0.0.1/x")
        rule.onNodeWithTag("tool-go").performScrollTo().performClick()
        rule.waitForIdle()
        assertEquals(listOf("http://127.0.0.1/x"), done)
        rule.onNodeWithTag("tool-form").assertDoesNotExist()
    }

    @Test fun aToolThatWantsNoSignInSaysSo() {
        toolStep = ToolStep.Open
        val wiki = LockboxItem("wiki", "Wiki", listOf("mcp.example.com"), true, signIn = true)
        show(box.copy(items = listOf(wiki)))
        tap("Sign in again")
        rule.onNodeWithTag("tool-go").performScrollTo().performClick()
        rule.waitForIdle()
        assertEquals("wiki", tool!!.again)
        rule.onNodeWithText("Wiki is connected. It wanted no sign-in. An agent asks you each time it uses it.").performScrollTo().assertExists()
        assertFalse(ToolSignIn(label = "Wiki", clientSecret = "s-test").toString().contains("s-test"))
    }

    @Test fun signingInAgainNeedsNothingTyped() {
        val google = LockboxItem("google", "Google, me@example.com", listOf("oauth2.googleapis.com", "www.googleapis.com"), true, signIn = true)
        show(box.copy(items = listOf(google)))
        tap("Sign in again")
        rule.onNodeWithTag("google-go").performScrollTo().assertIsEnabled().performClick()
        rule.waitForIdle()
        assertEquals("google", signIn!!.again)
        assertFalse(LockboxFacts.needsClientSecret(" {\"installed\": {}}"))
    }

    @Test fun theFormKnowsWhatEachWayNeeds() {
        val key = mapOf("key" to "k")
        assertNull(LockboxFacts.newKey("Notes", "", LockboxSend.Bearer, "", key, null))
        assertNull(LockboxFacts.newKey("Notes", "a.example.com", LockboxSend.Header, " ", key, null))
        assertEquals("header:X-Key", LockboxFacts.newKey("Notes", "a.example.com", LockboxSend.Header, "X-Key", key, null)!!.sendAs)
        assertNull(LockboxFacts.newKey("Notes", "a.example.com", LockboxSend.Basic, "", mapOf("username" to "me"), null))
        assertTrue(LockboxFacts.newKey("Notes, work", "a.example.com", LockboxSend.Bearer, "", key, box.copy(items = listOf(LockboxItem("notes-work", "", emptyList(), true))))!!.replace)
        assertEquals(listOf("a.example.com", "b.example.com"), LockboxFacts.sites("a.example.com, b.example.com\n"))
    }

    @Test fun theLockboxIsUnderWhatHqMayDo() {
        assertEquals(listOf(SettingsPage.Safety, SettingsPage.Lockbox), SettingsRoutes.stack("lockbox"))
    }
}
