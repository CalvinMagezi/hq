package example.hq.spike.notifs

/**
 * The notifications held right now. Memory only: nothing here is written to a file, a log, the HQ state or the network, and the
 * process ending ends it. The shade is the source of truth, so the listener refills this from it when it connects.
 */
object NotifStore {
    private var items: Map<String, NotifItem> = emptyMap()
    @Volatile private var onChange: () -> Unit = {}

    /** Called after any change so the provider can tell the launcher. Set by the listener and cleared by it. */
    fun watch(f: () -> Unit) { onChange = f }

    @Synchronized
    fun put(i: NotifItem, now: Long) {
        items = NotifCore.prune(items + (i.key to i), now)
        onChange()
    }

    @Synchronized
    fun remove(key: String) {
        if (key !in items) return
        items = items - key
        onChange()
    }

    /** Replaces everything, as the listener does when it connects or the phone unlocks. */
    @Synchronized
    fun replace(all: Collection<NotifItem>, now: Long) {
        items = NotifCore.prune(all.associateBy { it.key }, now)
        onChange()
    }

    /** The phone locked: keep the counts and reply targets, drop every word. */
    @Synchronized
    fun blank() {
        items = NotifCore.blanked(items)
        onChange()
    }

    /** The owner mutes an app, or the grant is revoked: forget what was held for it. */
    @Synchronized
    fun forget(pkg: String) {
        val next = items.filterValues { it.pkg != pkg }
        if (next.size != items.size) { items = next; onChange() }
    }

    @Synchronized
    fun clear() {
        if (items.isEmpty()) return
        items = emptyMap()
        onChange()
    }

    @Synchronized fun counts(): Map<String, Int> = NotifCore.counts(items.values)
    @Synchronized fun rows(): List<NotifItem> = NotifCore.order(items.values)
    @Synchronized fun size(): Int = items.size
}
