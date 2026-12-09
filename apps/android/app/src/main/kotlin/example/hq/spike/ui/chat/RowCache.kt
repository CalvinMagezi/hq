package example.hq.spike.ui.chat

/**
 * What HQ last said about one row of the chat (a reply's Undo, its saved memories, a settings card), kept for a short while.
 *
 * A row that asks HQ when it is drawn asks again every time the list scrolls it back into view: a quick scroll through an old chat
 * sent one request per such row, and a card that had to be read again showed "Loading" for a moment and changed the height of the
 * list under the reader's thumb. A row now starts from the last answer and asks only when that answer is old.
 */
class RowCache<T : Any>(private val ttlMs: Long, private val max: Int = 200, private val now: () -> Long = System::currentTimeMillis) {
    private val held = LinkedHashMap<String, Pair<Long, T>>()

    /** The answer, however old, to show while a new one is asked for; null when HQ was never asked. */
    @Synchronized fun last(key: String): T? = held[key]?.second

    /** The answer when it is recent enough that HQ need not be asked again. */
    @Synchronized fun fresh(key: String): T? = held[key]?.takeIf { now() - it.first <= ttlMs }?.second

    @Synchronized fun put(key: String, value: T) {
        held.remove(key)
        held[key] = now() to value
        while (held.size > max) held.remove(held.keys.first())
    }

    /** A change was made that makes the answer untrue: the next draw asks again. */
    @Synchronized fun forget(key: String) {
        held.remove(key)
    }
}
