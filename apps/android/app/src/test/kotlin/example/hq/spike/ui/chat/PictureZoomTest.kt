package example.hq.spike.ui.chat

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import example.hq.spike.ui.chat.blocks.Pictures
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class PictureZoomTest {
    private val view = Size(1000f, 2000f)
    private val picture = Size(3000f, 2000f)
    private val fitted = Zoom.fit(picture, view)
    private val most = Zoom.most(picture, fitted)

    @Test fun thePictureFitsTheScreenAndZoomsPastItsOwnDots() {
        assertEquals(1000f, fitted.width, 0.5f)
        assertEquals(6f, most, 0.01f)
    }

    @Test fun thePointUnderTheFingersStaysUnderThemAsItGrows() {
        val at = Offset(100f, 0f)
        val zoomed = Zoom(4f).gesture(at, Offset.Zero, 1.25f, most, fitted, view)
        // Content point under the fingers, before and after.
        assertEquals((at.x - 0f) / 4f, (at.x - zoomed.move.x) / zoomed.scale, 0.01f)
        assertEquals(5f, zoomed.scale, 0.01f)
    }

    @Test fun anEdgeNeverComesInFromTheEdgeOfTheScreen() {
        val dragged = Zoom(2f).gesture(Offset.Zero, Offset(9000f, 9000f), 1f, most, fitted, view)
        assertEquals(500f, dragged.move.x, 0.01f)
        // At twice the size it is still shorter than the screen, so it stays in the middle.
        assertEquals(0f, dragged.move.y, 0.01f)
    }

    @Test fun zoomStopsAtTheWholePictureAndAtTheMost() {
        assertEquals(Zoom(), Zoom(2f, Offset(300f, 0f)).gesture(Offset.Zero, Offset.Zero, 0.1f, most, fitted, view))
        assertEquals(most, Zoom(5f).gesture(Offset.Zero, Offset.Zero, 9f, most, fitted, view).scale, 0f)
    }

    @Test fun aDoubleTapFillsTheScreenAndTheNextGoesBack() {
        val inside = Zoom().doubleTap(Offset.Zero, most, fitted, view)
        assertEquals(3f, inside.scale, 0.01f)
        assertEquals(Zoom(), inside.doubleTap(Offset.Zero, most, fitted, view))
    }

    @Test fun aBigPictureIsReadSmaller() {
        assertEquals(1f, fullShare(3000, 2000), 0f)
        assertEquals(0.5f, fullShare(8192, 1000), 0.001f)
        assertEquals(12_000_000f, 4000f * fullShare(4000, 4000) * 4000f * fullShare(4000, 4000), 10_000f)
    }

    @Test fun linksToPicturesAreKnownHoweverTheyAreWritten() {
        val path = "Exports/2026-12/Edge Coder Evaluation Demo.png"
        assertEquals(path, Pictures.fromLink("vault:$path"))
        assertEquals(path, Pictures.fromLink(path))
        assertEquals(path, Pictures.fromLink("sandbox:/$path"))
        assertEquals(path, Pictures.fromLink("/api/vault-asset?path=Exports%2F2026-12%2FEdge+Coder+Evaluation+Demo.png".replace("+", "%20")))
        assertNull(Pictures.fromLink("https://example.com/a.png"))
        assertNull(Pictures.fromLink("content://media/1.png"))
        assertNull(Pictures.fromLink("vault:Notebooks/Plan.md"))
        assertNull(Pictures.fromLink("../secret.png"))
    }
}
