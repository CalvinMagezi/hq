package example.hq.spike.scribe

import kotlin.math.PI
import kotlin.math.ceil
import kotlin.math.cos
import kotlin.math.floor
import kotlin.math.min
import kotlin.math.sin

/**
 * Turns decoded sound (any rate, any number of channels, interleaved) into the 16 kHz mono the transcriber reads. Channels are
 * averaged. The rate is changed with a windowed sinc low pass, so what lies above the new rate's limit does not fold back into
 * the speech. Sound is taken in pieces of any size and gives the same samples however it is cut.
 */
class To16k(private val rate: Int, private val channels: Int) {
    private val step = rate.toDouble() / OUT
    private val cutoff = 0.95 * min(1.0, OUT.toDouble() / rate)
    private val half = ceil(ZEROS / cutoff).toInt()

    /** The filter's weights, by how far between two input samples the output one falls. */
    private val table: Array<FloatArray> = Array(PHASES) { p ->
        val at = p.toDouble() / PHASES
        val weights = DoubleArray(2 * half) { k ->
            val x = k - half + 1 - at
            val window = 0.5 + 0.5 * cos(PI * x / half)
            val y = PI * cutoff * x
            (if (x == 0.0) 1.0 else sin(y) / y) * window
        }
        val sum = weights.sum()
        FloatArray(weights.size) { (weights[it] / sum).toFloat() }
    }

    private var held = FloatArray(half) // silence before the first sample
    private var heldFrom = -half.toLong() // the input position of held[0]
    private var made = 0L // output samples so far
    private var frames = 0L // input frames so far

    /** [sound] holds `count` interleaved samples; a whole number of frames. */
    fun push(sound: FloatArray, count: Int = sound.size): FloatArray {
        val n = count / channels
        val mono = FloatArray(n) { i ->
            var sum = 0f
            for (c in 0 until channels) sum += sound[i * channels + c]
            sum / channels
        }
        frames += n
        if (rate == OUT) return mono
        held += mono
        return take(heldFrom + held.size)
    }

    /** The samples the filter still holds back, once the sound is over. */
    fun finish(): FloatArray {
        if (rate == OUT) return FloatArray(0)
        held += FloatArray(half + 1)
        val total = (frames * OUT + rate - 1) / rate
        return take(heldFrom + held.size, total)
    }

    private fun take(end: Long, total: Long = Long.MAX_VALUE): FloatArray {
        var out = FloatArray(1024)
        var n = 0
        while (made < total) {
            val t = made * step
            val whole = floor(t).toLong()
            if (whole + half >= end) break
            val weights = table[((t - whole) * PHASES).toInt().coerceIn(0, PHASES - 1)]
            val from = (whole - half + 1 - heldFrom).toInt()
            var y = 0f
            for (k in weights.indices) y += weights[k] * held[from + k]
            if (n == out.size) out = out.copyOf(n * 2)
            out[n++] = y
            made++
        }
        // Keep only what the next sample still reaches back to.
        val drop = (floor(made * step).toLong() - half + 1 - heldFrom).coerceIn(0, held.size.toLong()).toInt()
        held = held.copyOfRange(drop, held.size)
        heldFrom += drop
        return out.copyOf(n)
    }

    private companion object {
        const val OUT = 16_000
        const val ZEROS = 16.0
        const val PHASES = 512
    }
}
