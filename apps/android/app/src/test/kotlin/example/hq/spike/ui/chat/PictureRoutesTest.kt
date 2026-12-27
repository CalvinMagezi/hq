package example.hq.spike.ui.chat

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTouchInput
import example.hq.spike.data.HqClient
import example.hq.spike.ui.chat.blocks.LocalShowPicture
import example.hq.spike.ui.chat.blocks.PictureSource
import example.hq.spike.ui.chat.blocks.Pictures
import example.hq.spike.ui.inbox.InboxActions
import example.hq.spike.ui.inbox.InboxCard
import example.hq.spike.ui.inbox.InboxDetails
import example.hq.spike.ui.inbox.InboxWords
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** Every other way to a picture ends on the app's own full screen, and nothing covers it there. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "w360dp-h780dp-xhdpi")
class PictureRoutesTest {
    @get:Rule val rule = createComposeRule()

    private val shown = mutableListOf<PictureSource>()
    private val opened = mutableListOf<String>()
    private val read = mutableListOf<String>()

    private fun card(file: String): InboxCard = InboxWords.card(
        HqClient.InboxItem("n1", "fyi", "The board is ready", "Drawn.", "pending", "2026-12-01T12:00:00+00:00", null, null, null, emptyList(), file = file),
    )

    private fun details(card: InboxCard) {
        val actions = InboxActions(onOpenFile = { opened += it.id }, onRead = { read += it.id })
        rule.setContent { HqTheme { CompositionLocalProvider(LocalShowPicture provides { shown += it }) { InboxDetails(card, null, offline = false, actions = actions) } } }
    }

    @Test fun anInboxPictureOpensInTheAppAndCountsAsRead() {
        val path = "Exports/2026-12/Phone search brief.png"
        details(card(path))
        rule.onNodeWithText("Open file · Phone search brief.png").performScrollTo().performClick()
        assertEquals(listOf<PictureSource>(PictureSource.VaultFile(Pictures.at(path))), shown)
        assertEquals(listOf("n1"), read)
        assertEquals(emptyList<String>(), opened)
    }

    @Test fun anyOtherInboxFileStillGoesToTheAppThatReadsIt() {
        details(card("Exports/2026-12/Summary.pdf"))
        rule.onNodeWithText("Open file · Summary.pdf").performScrollTo().performClick()
        assertEquals(listOf("n1"), opened)
        assertEquals(emptyList<PictureSource>(), shown)
    }

    @Test fun openOnAnExportedPictureStaysInTheApp() {
        val ready = ExportState.Ready(ExportNote("Notebooks/Plan.md", "Plan", 0), ExportFormat.Png, "Plan.png", "image/png", "/tmp/Plan.png", 10)
        rule.setContent { HqTheme { CompositionLocalProvider(LocalShowPicture provides { shown += it }) { ExportOverlay(ready, ExportActions({}, {}, {}, {})) } } }
        rule.onNodeWithText("Open").performScrollTo().performClick()
        assertEquals(listOf<PictureSource>(PictureSource.OnPhone("/tmp/Plan.png", "Plan.png")), shown)
    }

    @Test fun aPictureCoversAPageItWasOpenedFrom() {
        var tapsUnder = 0
        val picture = Page.Picture(PictureSource.VaultFile(Pictures.at("Exports/2026-12/Board.png")))
        rule.setContent {
            HqTheme {
                ChatOverlays(ChatUiState(page = picture), ChatActions(), underPicture = { Box(Modifier.fillMaxSize().clickable { tapsUnder++ }) })
            }
        }
        rule.onNodeWithText("Board").assertExists()
        rule.onRoot().performTouchInput { click(center) }
        rule.waitForIdle()
        assertEquals(0, tapsUnder)
    }
}
