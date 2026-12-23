package online.agenthq.lexicon

/**
 * How a word sounds, roughly: its consonants, with the spellings that sound alike folded together. Speech mistakes are words that
 * sound like what was said ("quill firm" for "Quillfern"), which letter-by-letter edit distance misses. R and L count as one sound:
 * many speakers here swap them.
 */
fun soundKey(word: String): String {
    var s = word.lowercase().filter { it in 'a'..'z' }
    if (s.isEmpty()) return ""
    if (s.startsWith("kn")) s = s.drop(1)
    s = s.replace("ph", "f").replace("ck", "k").replace("gh", "g").replace("wh", "w")
    val out = StringBuilder()
    for (i in s.indices) {
        val c = when (s[i]) {
            'c' -> if (s.getOrNull(i + 1) in SOFTENS) "s" else "k"
            'q' -> "k"
            'x' -> "ks"
            'z' -> "s"
            'l' -> "r"
            'a', 'e', 'i', 'o', 'u' -> if (i == 0) "a" else ""
            // Heard as a sound only when the word starts with it.
            'h', 'w', 'y' -> if (i == 0) s[i].toString() else ""
            else -> s[i].toString()
        }
        for (x in c) if (out.lastOrNull() != x) out.append(x)
    }
    return out.toString()
}

private val SOFTENS = setOf('e', 'i', 'y')
