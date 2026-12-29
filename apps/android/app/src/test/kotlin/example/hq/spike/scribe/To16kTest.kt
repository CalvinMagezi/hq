package example.hq.spike.scribe

import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.sin
import kotlin.math.sqrt
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class To16kTest {
    private fun tone(hz: Double, rate: Int, seconds: Double = 0.5) = FloatArray((rate * seconds).toInt()) { (0.5 * sin(2 * PI * hz * it / rate)).toFloat() }

    private fun convert(sound: FloatArray, rate: Int, channels: Int = 1, piece: Int = sound.size): FloatArray {
        val to = To16k(rate, channels)
        val out = ArrayList<Float>()
        for (from in sound.indices step piece) out.addAll(to.push(sound.copyOfRange(from, minOf(from + piece, sound.size))).asList())
        out.addAll(to.finish().asList())
        return out.toFloatArray()
    }

    /** Loudness of the middle, away from the filter's start and end. */
    private fun rms(x: FloatArray): Double {
        val middle = x.copyOfRange(x.size / 4, x.size * 3 / 4)
        return sqrt(middle.sumOf { (it * it).toDouble() } / middle.size)
    }

    @Test fun `sound already at 16 kHz mono passes through`() {
        val x = tone(440.0, 16_000)
        assertArrayEquals(x, convert(x, 16_000), 0f)
    }

    @Test fun `the length follows the rate`() {
        for (rate in listOf(8_000, 22_050, 44_100, 48_000)) {
            assertEquals("$rate", 8_000, convert(tone(440.0, rate), rate).size)
        }
    }

    @Test fun `speech frequencies keep their place and loudness`() {
        for (rate in listOf(8_000, 44_100, 48_000)) {
            val out = convert(tone(440.0, rate), rate)
            val want = tone(440.0, 16_000)
            val worst = (out.size / 4 until out.size * 3 / 4).maxOf { abs(out[it] - want[it]) }
            assertTrue("$rate Hz is off by $worst", worst < 0.02f)
        }
    }

    @Test fun `what 16 kHz cannot hold is taken out instead of folding back`() {
        assertTrue(rms(convert(tone(12_000.0, 48_000), 48_000)) < 0.01)
    }

    @Test fun `channels are averaged`() {
        val stereo = floatArrayOf(0.2f, 0.4f, -1f, 1f, 0.5f, 0.5f)
        assertArrayEquals(floatArrayOf(0.3f, 0f, 0.5f), convert(stereo, 16_000, channels = 2), 1e-6f)
    }

    @Test fun `how the sound is cut into pieces changes nothing`() {
        val x = tone(1_000.0, 48_000)
        val whole = convert(x, 48_000)
        for (piece in listOf(1, 7, 960, 4_096)) assertArrayEquals("pieces of $piece", whole, convert(x, 48_000, piece = piece), 0f)
    }
}
