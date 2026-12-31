package online.agenthq.keys

import java.io.DataInputStream
import java.io.InputStream

/**
 * Which English word tends to follow which, so that "could ypu" reads as "could you" and not "could yup". For each
 * pair it holds how much likelier the second word is after the first than anywhere, as a natural log.
 * Words are their ranks in words_en, which the table is made from (scripts/make-word-pairs.py).
 */
internal class WordPairs private constructor(private val keys: IntArray, private val lifts: ByteArray) {
    /** The lift of [next] after [previous], or 0 when the pair is not held. */
    fun lift(previous: Int, next: Int): Float {
        if (previous !in 0..MAX_ID || next !in 0..MAX_ID) return 0f
        val at = keys.binarySearch(key(previous, next))
        return if (at < 0) 0f else (lifts[at].toInt() and 0xFF) / SCALE
    }

    companion object {
        val None = WordPairs(IntArray(0), ByteArray(0))
        private const val SCALE = 20f
        private const val MAX_ID = 0xFFFF
        private const val RECORD = 5

        // Flipped top bit, so that ids past 32767 still sort upward as signed numbers.
        private fun key(previous: Int, next: Int) = ((previous shl 16) or next) xor Int.MIN_VALUE

        /** A count, then for each pair two ids and the lift, sorted by the ids. */
        fun read(stream: InputStream): WordPairs {
            val data = DataInputStream(stream)
            val count = data.readInt()
            val bytes = ByteArray(count * RECORD)
            data.readFully(bytes)
            val keys = IntArray(count)
            val lifts = ByteArray(count)
            for (i in 0 until count) {
                val at = i * RECORD
                fun short(from: Int) = ((bytes[from].toInt() and 0xFF) shl 8) or (bytes[from + 1].toInt() and 0xFF)
                keys[i] = key(short(at), short(at + 2))
                lifts[i] = bytes[at + 4]
            }
            return WordPairs(keys, lifts)
        }
    }
}
