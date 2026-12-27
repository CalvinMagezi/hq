package example.hq.spike.ui.chat

import org.junit.Assert.assertArrayEquals
import org.junit.Test

class ModelViewTest {
    /** The same numbers as turnMatrix in the web view, so a drag turns a model the same way on both. */
    @Test fun theTurnMatchesTheWebView() {
        assertArrayEquals(floatArrayOf(1f, 0f, 0f, 0f, 1f, 0f, 0f, 0f, 1f), turnMatrix(0f, 0f), 1e-6f)
        assertArrayEquals(floatArrayOf(0f, 1f, 0f, 0f, 0f, 1f, 1f, 0f, 0f), turnMatrix(90f, 90f), 1e-6f)
    }
}
