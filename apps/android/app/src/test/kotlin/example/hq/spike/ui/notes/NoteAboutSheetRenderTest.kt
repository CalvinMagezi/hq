package example.hq.spike.ui.notes

import androidx.activity.ComponentActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import example.hq.spike.data.NoteVersion
import example.hq.spike.ui.theme.HqTheme
import example.hq.spike.ui.theme.Mts
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** About this note drawn for real. Saves a PNG when `HQ_RENDER_OUT` names a folder. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w360dp-h800dp-xxhdpi")
class NoteAboutSheetRenderTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private fun save(name: String) {
        val dir = System.getenv("HQ_RENDER_OUT") ?: return
        val view = rule.activity.window.decorView
        val bitmap = android.graphics.Bitmap.createBitmap(view.width.coerceAtLeast(1), view.height.coerceAtLeast(1), android.graphics.Bitmap.Config.ARGB_8888)
        rule.runOnUiThread { view.draw(android.graphics.Canvas(bitmap)) }
        File(dir).mkdirs()
        File(dir, "$name.png").outputStream().use { bitmap.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it) }
    }

    private val versions = listOf(
        NoteVersion(2, true, "scout", "agent", "2026-12-22T10:00:00+00:00", false, "unreviewed", null),
        NoteVersion(1, false, null, "human", "2026-12-01T10:00:00+00:00", false, "accepted", null),
    )

    private fun show(about: AboutView, actions: NotesActions) {
        rule.setContent { HqTheme { Box(Modifier.fillMaxSize().background(Mts.Surface000)) { NoteAboutSheet(about, actions) } } }
        rule.waitForIdle()
    }

    @Test fun theEarlierTextIsShownWithPutItBack() {
        var putBack = 0
        show(AboutView("Notebooks/a.md", versions, before = "Rent is due on the 5th.\n\nCall the landlord first."), NotesActions(onPutBack = { putBack++ }))
        save("note-about-put-back")
        rule.onNodeWithText("Before HQ changed it").assertIsDisplayed()
        rule.onNodeWithText("Rent is due on the 5th.").assertIsDisplayed()
        rule.onNodeWithText("scout, a helper", substring = true).assertIsDisplayed()
        rule.onNodeWithText("Put it back").performClick()
        assertEquals(1, putBack)
    }

    @Test fun withNothingKeptThereIsOnlyTheHistory() {
        show(AboutView("Notebooks/a.md", versions), NotesActions())
        rule.onNodeWithText("Versions").assertIsDisplayed()
        rule.onNodeWithText("Put it back").assertDoesNotExist()
        rule.onNodeWithText("Before HQ changed it").assertDoesNotExist()
    }
}
