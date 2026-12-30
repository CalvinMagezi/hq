package example.hq.spike.ui.pairing

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The scanner's decoder reads what the screen's encoder draws, at the size of a real pairing link. */
class QrCodeTest {
    private val link = "hqpair://ticket/" + "eyJ2IjozLCJrIjoicGFpciIsImlkIjoiZjEzODM5NWFiOGMwNjQwYjBiZjJkZGMyOTUxNDU2YTUyYzM1MDg1OTJkNjJhMzEzOTIxYWExNDgzZDFmZTJlMCJ9".repeat(3)

    private fun decode(text: String, scale: Int, rowPad: Int): String? {
        val m = QrCode.encode(text)
        val width = m.width * scale
        val height = m.height * scale
        val stride = width + rowPad
        val luma = ByteArray(stride * height) { 0xFF.toByte() }
        for (y in 0 until height) for (x in 0 until width) if (m.get(x / scale, y / scale)) luma[y * stride + x] = 0
        return QrCode.decode(luma, stride, width, height)
    }

    @Test fun aPairingLinkSurvivesTheRoundTrip() = assertEquals(link, decode(link, 4, 0))

    @Test fun cameraRowPaddingDoesNotMatter() = assertEquals(link, decode(link, 3, 24))

    @Test fun aSmallCodeAtALowResolutionStillReads() {
        val short = "hqpair://ticket/eyJ2IjozLCJrIjoicGFpciJ9"
        assertEquals(short, decode(short, 3, 0))
    }

    /**
     * A camera's view of [code]: [side] pixels wide in the middle of the frame, a little off the pixel grid, with
     * soft edges and sensor noise. [shift] moves it, so that each frame is sampled differently.
     */
    private fun photograph(code: String, width: Int, height: Int, side: Double, shift: Double): ByteArray {
        val m = QrCode.encode(code)
        val noise = java.util.Random((shift * 1000).toLong())
        val cell = side / m.width
        val x0 = (width - side) / 2 + shift
        val y0 = (height - side) / 2 + shift
        return ByteArray(width * height) { i ->
            var light = 0.0
            for (sy in 0 until 3) for (sx in 0 until 3) {
                val x = ((i % width) + (sx + 0.5) / 3 - x0) / cell
                val y = ((i / width) + (sy + 0.5) / 3 - y0) / cell
                light += if (x >= 0 && y >= 0 && x < m.width && y < m.height && m.get(x.toInt(), y.toInt())) 40.0 else 210.0
            }
            (light / 9 + noise.nextGaussian() * 6).toInt().coerceIn(0, 255).toByte()
        }
    }

    /** How many of eight frames read, with the code a fifth of the frame wide: what a tablet held normally sees. */
    private fun readsAFifthWide(width: Int, height: Int): Int = (0 until 8).count {
        QrCode.decode(photograph(link, width, height, width / 5.0, it * 0.37), width, width, height) == link
    }

    @Test fun aPairingLinkAFifthOfTheFrameWideReadsAtTheSizeTheScannerAsksFor() {
        val read = readsAFifthWide(QrCode.FRAME_WIDTH, QrCode.FRAME_HEIGHT)
        assertTrue("read $read of 8 frames", read >= 6)
    }

    @Test fun theCamerasDefaultFrameIsTooSmallForIt() {
        val read = readsAFifthWide(640, 480)
        assertTrue("read $read of 8 frames", read <= 1)
    }

    @Test fun aBlankFrameHasNoCode() {
        val blank = ByteArray(200 * 200) { 0x80.toByte() }
        assertNull(QrCode.decode(blank, 200, 200, 200))
    }
}
