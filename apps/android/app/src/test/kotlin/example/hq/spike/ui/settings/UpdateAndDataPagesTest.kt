package example.hq.spike.ui.settings

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.runtime.CompositionLocalProvider
import example.hq.spike.ui.webhost.LocalOpenWeb
import example.hq.spike.ui.webhost.WebPage
import example.hq.spike.ui.theme.HqTheme
import example.hq.spike.update.ChannelManifest
import example.hq.spike.update.UpdateState
import example.hq.spike.update.Updater
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h1200dp-xxhdpi")
class UpdateAndDataPagesTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val manifest = ChannelManifest("1.4.0", 140, "https://example.com/hq.apk", "0".repeat(64), 26, notes = mapOf("en" to listOf("Faster chat")), size = 40_000_000L)
    private val facts = Updater.Facts(installedVersion = "1.3.0", installedBuild = 130, release = "15")

    @Test fun theUpdatePageNamesBothVersionsAndTheNotes() {
        var opened = 0
        rule.setContent { HqTheme { UpdatePage(SettingsUi(update = UpdateState.Available(manifest), updateFacts = facts), SettingsActions(onUpdatePageOpened = { opened++ })) } }
        rule.onNodeWithText("On this phone").assertIsDisplayed()
        rule.onNodeWithText("1.3.0 · Build 130").assertIsDisplayed()
        rule.onNodeWithText("New version").assertIsDisplayed()
        rule.onNodeWithText("1.4.0 · Build 140").assertIsDisplayed()
        rule.onNodeWithText("Faster chat").assertIsDisplayed()
        assertEquals(1, opened)
    }

    @Test fun withNothingToInstallThePageSaysWhereItStands() {
        rule.setContent { HqTheme { UpdatePage(SettingsUi(update = UpdateState.UpToDate, updateFacts = facts), SettingsActions()) } }
        rule.onNodeWithText("Up to date").assertIsDisplayed()
        rule.onAllNodesWithText("What is new").assertCountEquals(0)
    }

    @Test fun aPhoneThatIsTooOldSaysSoAndKeepsWorking() {
        rule.setContent { HqTheme { UpdatePage(SettingsUi(update = UpdateState.NeedsNewerAndroid(34, "1.4.0"), updateFacts = facts), SettingsActions()) } }
        rule.onNodeWithText("This update needs a newer Android").assertIsDisplayed()
    }

    @Test fun theUpdateCardOpensThePage() {
        val pages = mutableListOf<SettingsPage>()
        rule.setContent { HqTheme { UpdateCard(SettingsUi(update = UpdateState.Available(manifest)), SettingsActions(onPage = { pages += it })) } }
        rule.onNodeWithText("Update ready").assertIsDisplayed()
        rule.onNodeWithText("See update").performClick()
        assertEquals(listOf(SettingsPage.Update), pages)
    }

    @Test fun theLineUnderTheBarSaysAVersionIsReadyAndOpensTheUpdatePage() {
        var updates = 0
        var notNow = 0
        rule.setContent { HqTheme { UpdateLine(SettingsUi(update = UpdateState.Available(manifest)), { updates++ }, { notNow++ }) } }
        rule.onNodeWithText("AgentHQ 1.4.0 is ready to install").assertIsDisplayed()
        rule.onNodeWithText("Update").performClick()
        rule.onNodeWithText("Not now").performClick()
        assertEquals(1, updates)
        assertEquals(1, notNow)
    }

    @Test fun theLineStaysAwayWhileNotNowHoldsAndWhenNothingIsReady() {
        rule.setContent {
            HqTheme {
                androidx.compose.foundation.layout.Column {
                    UpdateLine(SettingsUi(update = UpdateState.Available(manifest), updateHidden = true), {}, {})
                    UpdateLine(SettingsUi(update = UpdateState.UpToDate), {}, {})
                }
            }
        }
        rule.onAllNodesWithText("AgentHQ 1.4.0 is ready to install").assertCountEquals(0)
    }

    @Test fun mobileDataAsksAboutAnyNetworkAndCanForgetWifi() {
        val asked = mutableListOf<Boolean>()
        var forgot = 0
        rule.setContent { HqTheme { Page { MobileData(SettingsUi(wifiFree = 2, wifiPaid = 1), SettingsActions(onAskAnyNetwork = { asked += it }, onForgetWifi = { forgot++ })) } } }
                rule.onNodeWithText("2 free · 1 paid by the MB").assertIsDisplayed()
        rule.onNodeWithText("Ask before big downloads on any network").performClick()
        assertEquals(listOf(true), asked)
        rule.onNodeWithText("Forget").performClick()
        assertEquals(1, forgot)
    }

    @Test fun mobileDataCountsChatsUnderEverythingElse() {
        rule.setContent { HqTheme { Page { MobileData(SettingsUi(), SettingsActions()) } } }
        rule.onNodeWithText("MOBILE DATA USED BY HQ SINCE THIS UPDATE").performScrollTo().assertIsDisplayed()
        rule.onNodeWithText("Chats and everything else, about").performScrollTo().assertIsDisplayed()
    }

    @Test @Config(sdk = [27], qualifiers = "w390dp-h1200dp-xxhdpi") fun beforeAndroid9MobileDataLeavesOutWhatItCannotCount() {
        rule.setContent { HqTheme { Page { MobileData(SettingsUi(), SettingsActions()) } } }
        rule.onAllNodesWithText("Chats and everything else, about").assertCountEquals(0)
    }

    @Test fun mobileDataHasNoForgetWhenNoWifiIsKnown() {
        rule.setContent { HqTheme { Page { MobileData(SettingsUi(), SettingsActions()) } } }
        rule.onAllNodesWithText("Forget").assertCountEquals(0)
    }

    @Test fun theAssistantRowSitsUnderPermissionsAndPrivacyAndOpensThePage() {
        val pages = mutableListOf<SettingsPage>()
        val row = HomeRow(SettingsPage.Assistant, "assistant", "Phone assistant", "Not set up")
        rule.setContent { HqTheme { SettingsHost(SettingsUi(open = true, loaded = true, stack = listOf(SettingsPage.Privacy), phone = listOf(row)), SettingsActions(onPage = { pages += it })) } }
        rule.onNodeWithText("Phone assistant").performScrollTo().assertIsDisplayed()
        rule.onNodeWithText("Not set up").assertIsDisplayed()
        rule.onNodeWithText("Phone assistant").performClick()
        assertEquals(listOf(SettingsPage.Assistant), pages)
    }

    @Test fun homeIsShortAndLeavesOutTheWorkPlaces() {
        val rows = listOf(
            HomeRow(SettingsPage.Background, "background", "Background work", "On"),
            HomeRow(SettingsPage.Calendar, "calendar", "Calendar", "No access", warn = true),
        )
        rule.setContent { HqTheme { SettingsHost(SettingsUi(open = true, loaded = true, phone = rows), SettingsActions()) } }
        listOf("AI service and keys", "Updates", "Permissions and privacy", "What HQ may do", "Backup and moving phones").forEach { assertTrue(it, rule.onAllNodesWithText(it).fetchSemanticsNodes().isNotEmpty()) }
        assertTrue(rule.onAllNodesWithText("1 needs a look").fetchSemanticsNodes().isNotEmpty())
        listOf("Tasks", "Helpers", "Reminders", "Spending limits", "What HQ remembers", "Messaging apps").forEach { rule.onAllNodesWithText(it).assertCountEquals(0) }
    }

    @Test fun computerScreensAndTheLockboxOpenFromHome() {
        val pages = mutableListOf<SettingsPage>()
        val web = mutableListOf<WebPage>()
        rule.setContent {
            HqTheme { CompositionLocalProvider(LocalOpenWeb provides { web += it }) { SettingsHost(SettingsUi(open = true, loaded = true), SettingsActions(onPage = { pages += it })) } }
        }
        rule.onNodeWithText("Computer screens").performScrollTo().performClick()
        rule.onNodeWithText("Lockbox").performScrollTo().performClick()
        assertEquals(listOf(WebPage.Screen), web)
        assertEquals(listOf(SettingsPage.Lockbox), pages)
    }
}
