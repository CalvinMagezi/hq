package example.hq.spike.ui.chat

import android.graphics.Bitmap
import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ApplicationProvider
import example.hq.spike.R
import example.hq.spike.ui.chat.blocks.Attachment
import example.hq.spike.ui.chat.blocks.BlockActions
import example.hq.spike.ui.chat.blocks.ChatPictures
import example.hq.spike.ui.chat.blocks.Inline
import example.hq.spike.ui.chat.blocks.InlineLinks
import example.hq.spike.ui.chat.blocks.loadPicture
import example.hq.spike.ui.chat.blocks.typedText
import example.hq.spike.ui.theme.HqTheme
import java.io.File
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w360dp-h640dp-xhdpi")
class ChatPolishTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private fun attached(name: String, size: Long = 2_000) = Attachment(name, "_media/web/t/$name", "", size)

    @Test fun onlyPhotosAreDrawnAsPictures() {
        assertTrue(ChatPictures.shows(attached("IMG_1.JPG")))
        assertTrue(ChatPictures.shows(attached("shot.png")))
        assertFalse(ChatPictures.shows(attached("notes.pdf")))
        assertFalse(ChatPictures.shows(attached("drawing.svg")))
        assertFalse("a very large one stays a card", ChatPictures.shows(attached("huge.jpg", ChatPictures.MAX_BYTES + 1)))
        assertEquals("a long screenshot is cut to a shape the chat can hold", 0.6f, ChatPictures.shape(1080, 12_000))
        assertEquals(1f, ChatPictures.scale(400, 300))
        assertEquals(0.25f, ChatPictures.scale(2880, 2000))
    }

    @Test fun aPictureIsFetchedOnceAndKeptSmall() = runBlocking {
        val cache = ApplicationProvider.getApplicationContext<android.app.Application>().cacheDir
        var fetched = 0
        val fetch: suspend (String, File) -> Unit = { _, to ->
            fetched++
            to.outputStream().use { Bitmap.createBitmap(1600, 1200, Bitmap.Config.ARGB_8888).compress(Bitmap.CompressFormat.PNG, 100, it) }
        }
        val first = loadPicture(cache, "_media/web/t/a.png", fetch)
        assertNotNull(first)
        assertTrue(first!!.width <= ChatPictures.MAX_WIDTH)
        assertNotNull(loadPicture(cache, "_media/web/t/a.png", fetch))
        assertEquals(1, fetched)
        assertEquals("nothing else is left behind", listOf(ChatPictures.keptName("_media/web/t/a.png")), File(cache, "chat-thumbs").list()!!.toList())
    }

    @Test fun aSentPhotoShowsAsAPicture() {
        val photo = attached("IMG_2.jpg")
        ChatPictures.held.put(photo.path, Bitmap.createBitmap(720, 540, Bitmap.Config.ARGB_8888))
        rule.setContent { HqTheme { UserBubble("", sending = false, files = listOf(photo)) } }
        rule.onNodeWithContentDescription("Open IMG_2.jpg").assertIsDisplayed().assertHeightIsAtLeast(150.dp)
        rule.onNodeWithText("IMG_2.jpg").assertDoesNotExist()
    }

    @Test fun addressesInWhatTheOwnerTypedCanBeTapped() {
        val text = "See https://example.com/a_b, and (https://example.org/x). Not https:// alone, or **this**"
        assertEquals(listOf("https://example.com/a_b", "https://example.org/x"), Inline.addresses(text).map { text.substring(it) })
        val opened = mutableListOf<String>()
        val typed = typedText(text, InlineLinks(onOpenNote = {}, onOpenUrl = { opened += it }))
        assertEquals("what was typed is shown as typed", text, typed.text)
        assertEquals(2, typed.getLinkAnnotations(0, typed.length).size)
    }

    @Test fun theLatestButtonSaysWhenAReplyIsWaiting() {
        assertEquals(R.string.chat_latest, LatestLabel.of("r1", "r1", writing = false))
        assertEquals(R.string.chat_new_reply, LatestLabel.of("r1", "r2", writing = false))
        assertEquals(R.string.chat_new_reply, LatestLabel.of("r1", "r1", writing = true))
    }

    @Test fun theMessageBeingActedOnStaysInViewAboveItsActions() {
        val reply = UiMessage("r1", Speaker.Reply, "Open Settings, then Battery.")
        val state = ChatUiState(threadId = "t", messages = listOf(reply), pressed = "r1")
        rule.setContent { HqTheme { MessageActionsSheet(state, reply, BlockActions(), ChatActions()) } }
        rule.onNodeWithText("Open Settings, then Battery.").assertIsDisplayed().assertHeightIsAtLeast(20.dp)
        rule.onNodeWithText("Copy text").assertIsDisplayed()
    }

    @Test fun selectingAReplyReadsWithoutItsMarks() {
        rule.setContent { HqTheme { SelectTextPage("## Short answer\n\nYes, **for one**.", {}, BlockActions()) } }
        rule.onNodeWithText("Short answer").assertIsDisplayed()
        rule.onNodeWithText("Yes, for one.").assertIsDisplayed()
        assertTrue(rule.onAllNodesWithText("**", substring = true).fetchSemanticsNodes().isEmpty())
    }
}
