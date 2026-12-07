package example.hq.spike.ui.notes

/**
 * Keys for a lazy list whose rows have no id of their own. A lazy list throws when two rows share a
 * key, and rows built from content can match: two identical broken links in one note, two comments
 * on one block. [unique] keeps the natural key and tells repeats apart by how many came before, so a
 * row keeps its key when an unrelated row above it is removed.
 */
internal object ListKeys {
    fun <T> unique(rows: List<T>, natural: (T) -> String): List<String> {
        val used = HashSet<String>()
        val seen = HashMap<String, Int>()
        return rows.map { row ->
            val base = natural(row)
            var n = seen[base] ?: 0
            var key: String
            do {
                n++
                key = if (n == 1) base else "$base#$n"
            } while (!used.add(key))
            seen[base] = n
            key
        }
    }
}
