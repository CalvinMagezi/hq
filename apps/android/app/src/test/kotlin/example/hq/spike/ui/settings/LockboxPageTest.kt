package example.hq.spike.ui.settings

import androidx.activity.ComponentActivity
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import example.hq.spike.data.GooglePlace
import example.hq.spike.data.GoogleSignIn
import example.hq.spike.data.LockboxAccess
import example.hq.spike.data.LockboxCaller
import example.hq.spike.data.LockboxImported
import example.hq.spike.data.KnownTool
import example.hq.spike.data.LockboxItem
import example.hq.spike.data.LockboxPermission
import example.hq.spike.data.LockboxState
import example.hq.spike.data.LockboxUse
import example.hq.spike.data.LockboxWho
import example.hq.spike.data.LoginRun
import example.hq.spike.data.NewLockboxKey
import example.hq.spike.data.ToolSignIn
import example.hq.spike.ui.secrets.SecretEntryWindow
import example.hq.spike.ui.theme.HqTheme
import java.time.Instant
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

/** The Lockbox: its tools, logins and agents, connecting a tool, setting a level, and shutting it. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h2000dp-xxhdpi")
class LockboxPageTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @org.junit.Before fun english() = java.util.Locale.setDefault(java.util.Locale.ENGLISH)

    private val now = Instant.parse("2026-12-24T12:00:00Z")
    private val claude = LockboxCaller(LockboxWho("agent", "grant:1"), "Claude", LockboxCaller.Kind.Connection, LockboxAccess.Act, asks = true)
    private val helpers = LockboxCaller(LockboxWho("helpers"), "Coding helpers", LockboxCaller.Kind.Helpers, LockboxAccess.Act, asks = true)
    private val wiki = LockboxItem("wiki", "Wiki", listOf("mcp.example.com"), true, signIn = true)
    private val box = LockboxState(
        items = listOf(wiki, LockboxItem("notes", "Notes, work", listOf("api.example.com"), true)), shut = false, trouble = null,
        permissions = listOf(LockboxPermission(claude.who, "wiki", LockboxAccess.Look), LockboxPermission(LockboxWho("device", "Laptop"), "notes", LockboxAccess.Look)),
        uses = listOf(LockboxUse(now.epochSecond - 300, "grant:1", "wiki", "search", ok = false)),
        callers = listOf(claude, helpers),
    )
    private val done = mutableListOf<String>()
    private var added: NewLockboxKey? = null
    private var signIn: GoogleSignIn? = null
    private var places = emptyList<GooglePlace>()
    private var tool: ToolSignIn? = null
    private var toolStep = ToolStep.SignIn
    private var tab by mutableStateOf(LockboxTab.Tools)
    private var sheet by mutableStateOf<LockboxSheet?>(null)
    private var run by mutableStateOf<LoginShown?>(null)

    private fun show(b: LockboxState? = box, unread: Boolean = false) {
        val actions = LockboxActions(
            onAdd = { added = it; true }, onRemove = { done += "remove $it" }, onSwitch = { n, on -> done += "$n $on" },
            onShut = { done += "shut $it" }, onTakeBack = { done += "back ${it.who.name}" }, onRetry = { done += "retry" },
            onLevel = { c, access, item, back, forSecs -> done += "${c.name} ${access.wire} $item" + (forSecs?.let { " for $it" } ?: ""); sheet = back },
            onGoogle = { signIn = it; true }, onFinishGoogle = { done += it; true }, googleFound = { places }, onImport = { done += "import" },
            onTool = { tool = it; toolStep }, onFinishTool = { done += it; true }, onOpenAgain = { done += "again" },
            onSignIn = { name, _ -> done += "sign in $name" }, onAnswerSignIn = { card, yes -> done += "$card $yes" },
        )
        rule.setContent { HqTheme { LockboxContent(b, unread, busy = false, error = null, tab, { tab = it }, sheet, { sheet = it }, run, actions, now) } }
    }

    private fun tap(text: String) = rule.onNodeWithText(text).performScrollTo().performClick()
    private fun press(tag: String) = rule.onNodeWithTag(tag).performScrollTo().performClick()

    /** A button at the foot of a sheet, which does not scroll. */
    private fun foot(tag: String) = rule.onNodeWithTag(tag).performClick()

    @Test fun aToolSaysWhoMayUseItAndALevelIsSetInTwoTaps() {
        show()
        rule.onNodeWithText("HQ, Claude").assertIsDisplayed()
        press("item-wiki")
        rule.onNodeWithText("Sent only to mcp.example.com").assertIsDisplayed()
        rule.onNodeWithText("search \u00b7 refused \u00b7 5 min ago").performScrollTo().assertIsDisplayed()
        rule.onNodeWithContentDescription("Coding helpers in Wiki: Asks first. Change").performScrollTo().assertIsDisplayed()
        rule.onNodeWithContentDescription("Claude in Wiki: Look. Change").performScrollTo().performClick()
        rule.onNodeWithText("What Claude reads there goes to Anthropic.").assertIsDisplayed()
        press("level-change")
        assertTrue(done.isEmpty())
        foot("lockbox-done")
        assertEquals(listOf("Claude change wiki"), done)
        rule.waitForIdle()
        rule.onNodeWithTag("lockbox-tool-sheet").assertExists()
    }

    @Test fun aKeyHasNoSaveLevel() {
        sheet = LockboxSheet.Level("notes", claude.who, LockboxSheet.Item("notes"))
        show()
        rule.onNodeWithTag("level-act").assertExists()
        rule.onNodeWithTag("level-change").assertDoesNotExist()
        rule.onNodeWithText("You have not chosen yet. It asks you before its first use.").assertIsDisplayed()
    }

    @Test fun oneTapShutsAnAgentOutOfEveryTool() {
        show()
        foot("lockbox-tab-agents")
        rule.onNodeWithText("No tools").assertExists()
        rule.onNodeWithText("May read with Notes, work").assertIsDisplayed()
        tap("Revoke")
        tap("1 tool")
        rule.onNodeWithText("Never gets a password").assertIsDisplayed()
        rule.onNodeWithText("Stop Claude using my tools").performClick()
        assertEquals(listOf("back Laptop", "Claude off null"), done)
    }

    @Test fun websiteLoginsSayWhoseTheyAreAndALongListIsSearched() {
        val logins = (1..12).map { LockboxItem("shop_$it", "shop$it.example.com", listOf("shop$it.example.com"), on = it == 12, login = true, account = "sam$it@example.com") }
        tab = LockboxTab.Logins
        show(box.copy(items = box.items + logins, imported = LockboxImported(12, 0, 1, 3)))
        rule.onNodeWithText("12 added, 0 updated, 1 already here, 3 left out.").performScrollTo().assertIsDisplayed()
        rule.onNodeWithText("4 more. Search to find one.").performScrollTo().assertIsDisplayed()
        rule.onNodeWithTag("lockbox-find").performScrollTo().performTextInput("SAM12")
        rule.onNodeWithText("sam12@example.com\nTyped only on shop12.example.com").performScrollTo().assertIsDisplayed()
        rule.onNodeWithContentDescription("Sign in with shop12.example.com on Chrome").performClick()
        run = LoginShown("shop_12", LoginRun.Waiting("1", "card", "Sign in to shop12?", "HQ types it."))
        rule.waitForIdle()
        tap("Allow")
        tap("Bring in from a password manager")
        assertEquals(listOf("sign in shop_12", "card true", "import"), done)
    }

    @Test fun aWebsiteLoginIsNamedTheWayTheBrowserToolTakes() {
        assertEquals("my_shop", LockboxFacts.nameFrom("My shop", LockboxSend.Typed))
        assertEquals("site_9gag", LockboxFacts.nameFrom("9gag", LockboxSend.Typed))
        assertEquals("my-shop", LockboxFacts.nameFrom("My shop", LockboxSend.Bearer))
    }

    @Test fun removingAsksOnceMore() {
        sheet = LockboxSheet.Item("notes")
        show()
        rule.onNodeWithText("Turn off").performClick()
        rule.onNodeWithText("Remove").performClick()
        assertEquals(listOf("notes false"), done)
        rule.onNodeWithText("Remove for good").performClick()
        assertEquals(listOf("notes false", "remove notes"), done)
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
        press("pick-key")
        rule.onNodeWithTag("lockbox-save").assertIsNotEnabled()
        assertFalse(SecretEntryWindow.held(rule.activity.window))
        rule.onNodeWithTag("lockbox-key").performScrollTo().performTextInput("sk-test")
        rule.waitForIdle()
        assertTrue(SecretEntryWindow.held(rule.activity.window))
        rule.onNodeWithTag("lockbox-label").performScrollTo().performTextInput("Notes, work")
        rule.onNodeWithTag("lockbox-sites").performScrollTo().performTextInput("api.example.com")
        rule.onNodeWithTag("lockbox-save").assertIsEnabled()
        foot("lockbox-save")
        rule.waitForIdle()
        val key = added!!
        assertEquals("notes-work", key.name)
        assertEquals("bearer", key.sendAs)
        assertEquals(mapOf("key" to "sk-test"), key.values)
        assertFalse(key.replace)
        // Nobody was chosen, so nothing is said for anybody.
        assertTrue(key.agents.isEmpty())
        assertNull(sheet)
        assertFalse(SecretEntryWindow.held(rule.activity.window))
    }

    @Test fun gitHubIsOnePressWithNothingToType() {
        show(box)
        press("pick-github")
        rule.onNodeWithTag("github-go").assertIsEnabled()
    }

    @Test fun googleOpensInTheBrowserAndIsFinishedByItsAddress() {
        show(box.copy(items = emptyList(), permissions = emptyList(), uses = emptyList()))
        press("pick-google")
        rule.onNodeWithTag("google-go").assertIsNotEnabled()
        rule.onNodeWithTag("google-client").performScrollTo().performTextInput("1-a.apps.googleusercontent.com")
        rule.waitForIdle()
        assertTrue(SecretEntryWindow.held(rule.activity.window))
        rule.onNodeWithTag("google-go").assertIsNotEnabled()
        rule.onNodeWithTag("google-secret").performScrollTo().performTextInput("s")
        tap("Read only")
        foot("google-go")
        rule.waitForIdle()
        assertEquals(listOf("", "1-a.apps.googleusercontent.com", "s", false), signIn!!.run { listOf(again, clientId, clientSecret, maySave) })
        assertFalse(SecretEntryWindow.held(rule.activity.window))
        press("google-address")
        rule.onNodeWithTag("google-address").performTextInput("http://127.0.0.1/x")
        press("google-finish")
        rule.waitForIdle()
        assertEquals(listOf("http://127.0.0.1/x"), done)
    }

    @Test fun aKnownToolIsConnectedWithNothingTypedAndWhoMayUseItIsSaidFirst() {
        show(box.copy(items = emptyList(), permissions = emptyList(), knownTools = listOf(KnownTool("Notion", "https://mcp.example.com/mcp"))))
        press("pick-notion")
        rule.onNodeWithContentDescription("Claude in Notion: Look. Change").performScrollTo().performClick()
        rule.onNodeWithContentDescription("Claude in Notion: Save. Change").assertExists()
        foot("tool-go")
        rule.waitForIdle()
        assertEquals(listOf("", "Notion", "https://mcp.example.com/mcp", "", "", true), tool!!.run { listOf(again, label, url, clientId, clientSecret, onItsOwn) })
        assertEquals(listOf(claude.who to LockboxAccess.Save, helpers.who to LockboxAccess.Off), tool!!.agents.map { it.who to it.access })
        tap("Continue to Notion")
        rule.onNodeWithTag("tool-address").performScrollTo().performTextInput("http://127.0.0.1/x")
        press("tool-finish")
        rule.waitForIdle()
        assertEquals(listOf("again", "http://127.0.0.1/x"), done)
    }

    @Test fun aToolThatWantsNoSignInSaysSo() {
        toolStep = ToolStep.Open
        sheet = LockboxSheet.Item("wiki")
        show()
        rule.onNodeWithText("Sign in again").performClick()
        foot("tool-go")
        rule.waitForIdle()
        assertEquals("wiki", tool!!.again)
        assertTrue(tool!!.agents.isEmpty())
        rule.onNodeWithText("Wiki is connected. It wanted no sign-in. An agent asks you each time it uses it.").assertExists()
        assertFalse(ToolSignIn(label = "Wiki", clientSecret = "s-test").toString().contains("s-test"))
    }

    @Test fun signingInToGoogleAgainNeedsNothingTyped() {
        val google = LockboxItem("google", "Google, me@example.com", listOf("oauth2.googleapis.com", "www.googleapis.com"), true, signIn = true)
        sheet = LockboxSheet.Item("google", fresh = true)
        show(box.copy(items = listOf(google)))
        rule.onNodeWithText("Google, me@example.com is connected").assertExists()
        rule.onNodeWithText("Sign in again").performClick()
        foot("google-go")
        rule.waitForIdle()
        assertEquals("google", signIn!!.again)
        assertFalse(LockboxFacts.needsClientSecret(" {\"installed\": {}}"))
    }

    @Test fun aGoogleClientOnAComputerIsOnePress() {
        places = listOf(GooglePlace("laptop", "gws"), GooglePlace("laptop", "gws-work"))
        sheet = LockboxSheet.Google()
        show(box.copy(items = emptyList()))
        rule.onNodeWithText("HQ found yours on laptop").assertExists()
        rule.onNodeWithTag("google-client").assertDoesNotExist()
        tap("laptop, gws-work")
        foot("google-go")
        rule.waitForIdle()
        assertEquals(places[1], signIn!!.from)
        assertEquals("", signIn!!.clientId)
    }

    @Test fun anotherClientCanStillBeTyped() {
        places = listOf(GooglePlace("laptop", "gws"))
        sheet = LockboxSheet.Google()
        show(box.copy(items = emptyList()))
        tap("Use another client ID")
        rule.onNodeWithTag("google-found").assertDoesNotExist()
        rule.onNodeWithTag("google-client").assertExists()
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
        assertEquals(listOf(SettingsPage.Lockbox), SettingsRoutes.stack("lockbox"))
    }
}
