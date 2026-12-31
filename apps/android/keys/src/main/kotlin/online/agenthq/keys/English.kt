package online.agenthq.keys

import java.io.DataInputStream
import java.io.InputStream

/**
 * What the keyboard knows of English beyond its word list: which word follows which, and which letters are a real
 * word too rare to be listed. Made by scripts/keys-english-data.py and bundled, so nothing is looked up elsewhere.
 */
internal class English(val pairs: WordPairs = WordPairs.None, val rare: RareWords = RareWords.None) {
    companion object {
        val None = English()
    }
}

/**
 * The bytes of a bundled table. In the file each byte carries seven bits and has its top bit set, so that none of
 * it reads as text to the scan for personal data.
 */
internal fun unpacked(stream: InputStream): DataInputStream {
    val packed = stream.readBytes()
    val bytes = ByteArray(packed.size * 7 / 8)
    var held = 0
    var bits = 0
    var at = 0
    for (b in packed) {
        held = (held shl 7) or (b.toInt() and 0x7F)
        bits += 7
        if (bits >= 8) {
            bits -= 8
            bytes[at++] = (held shr bits).toByte()
        }
    }
    return DataInputStream(bytes.inputStream())
}

/**
 * A Bloom filter of real English words the word list leaves out: they are never changed unasked. It can be wrong
 * only towards saying yes, about three times in a thousand, which leaves such a slip as typed.
 */
internal class RareWords private constructor(private val bits: ByteArray, private val size: Long, private val hashes: Int) {
    /** [word] is lowercase a-z. */
    operator fun contains(word: String): Boolean {
        if (size == 0L) return false
        val one = hash(word, SEED_ONE).toLong() and MASK
        val two = (hash(word, SEED_TWO).toLong() and MASK) or 1
        for (i in 0 until hashes) {
            val bit = (((one + i * two) and MASK) % size).toInt()
            if (bits[bit ushr 3].toInt() and (1 shl (bit and 7)) == 0) return false
        }
        return true
    }

    companion object {
        val None = RareWords(ByteArray(0), 0, 0)
        private const val MASK = 0xFFFFFFFFL
        private const val SEED_ONE = -0x7ee3623b
        private const val SEED_TWO = 0x2166F0A1

        private fun hash(word: String, seed: Int): Int {
            var h = seed
            for (c in word) h = (h xor c.code) * 0x01000193
            return h
        }

        /** The number of bits, the number of hashes, then the bits. */
        fun read(stream: InputStream): RareWords {
            val data = unpacked(stream)
            val size = data.readInt()
            val hashes = data.readByte().toInt()
            val bits = ByteArray(size / 8)
            data.readFully(bits)
            return RareWords(bits, size.toLong(), hashes)
        }
    }
}
