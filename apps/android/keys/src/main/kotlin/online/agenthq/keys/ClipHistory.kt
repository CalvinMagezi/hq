package online.agenthq.keys

import java.util.Base64

internal data class Clip(val text: String, val copiedAt: Long, val pinned: Boolean = false)

/**
 * Recent copies. An unpinned one goes after [KEEP_MS]; a pinned one stays until removed. Secrets are never
 * taken in (see [looksSecret]). [save] and [load] are the whole of what reaches storage.
 */
internal class ClipHistory {
    private val clips = mutableListOf<Clip>()

    /** The newest copy already looked at, so one that was removed does not come back from the system clipboard. */
    private var seenUpTo = 0L
    private var pastedAt = -1L

    /** Whether there is anything in [save] that was not there last time. */
    var changed = false
        private set

    fun hasSeen(copiedAt: Long) = copiedAt <= seenUpTo

    /** Takes in a copy made at [copiedAt]. False when it was not kept. */
    fun offer(text: String, copiedAt: Long, now: Long): Boolean {
        if (hasSeen(copiedAt)) return false
        seenUpTo = copiedAt
        changed = true
        if (text.isBlank() || text.length > MAX_LENGTH || now - copiedAt >= KEEP_MS || looksSecret(text)) return false
        val pinned = clips.any { it.text == text && it.pinned }
        clips.removeAll { it.text == text }
        clips.add(0, Clip(text, copiedAt, pinned))
        trim(now)
        return true
    }

    /** Marks a copy as looked at without keeping it. */
    fun skip(copiedAt: Long) {
        if (hasSeen(copiedAt)) return
        seenUpTo = copiedAt
        changed = true
    }

    /** Pinned first, then newest first. */
    fun list(now: Long): List<Clip> {
        trim(now)
        return clips.sortedWith(compareByDescending<Clip> { it.pinned }.thenByDescending { it.copiedAt })
    }

    /** A copy made in the last [FRESH_MS] and not yet pasted from here, to offer above the keys. */
    fun fresh(now: Long): Clip? =
        clips.maxByOrNull { it.copiedAt }?.takeIf { now - it.copiedAt < FRESH_MS && it.copiedAt != pastedAt }

    /** The owner pasted this copy, so it is not offered again in the next box. It stays in the list. */
    fun pasted(copiedAt: Long) {
        pastedAt = copiedAt
    }

    fun togglePin(text: String, now: Long) {
        val i = clips.indexOfFirst { it.text == text }
        if (i < 0) return
        // Unpinning starts the hour again, so the clip does not vanish under the finger.
        clips[i] = clips[i].let { if (it.pinned) it.copy(pinned = false, copiedAt = now) else it.copy(pinned = true) }
        changed = true
        trim(now)
    }

    fun remove(text: String) {
        if (clips.removeAll { it.text == text }) changed = true
    }

    /** Removes everything that is not pinned. */
    fun clear() {
        if (clips.removeAll { !it.pinned }) changed = true
    }

    private fun trim(now: Long) {
        val before = clips.size
        clips.removeAll { !it.pinned && now - it.copiedAt >= KEEP_MS }
        var unpinned = 0
        var pinned = 0
        clips.sortByDescending { it.copiedAt }
        clips.removeAll { if (it.pinned) ++pinned > MAX_PINNED else ++unpinned > MAX_RECENT }
        if (clips.size != before) changed = true
    }

    fun save(): String = buildString {
        changed = false
        append(seenUpTo).append('\n')
        for (c in clips) {
            val text = Base64.getEncoder().encodeToString(c.text.toByteArray())
            append(if (c.pinned) '1' else '0').append(' ').append(c.copiedAt).append(' ').append(text).append('\n')
        }
    }

    fun load(saved: String) {
        val lines = saved.lineSequence().iterator()
        if (!lines.hasNext()) return
        seenUpTo = lines.next().toLongOrNull() ?: return
        clips.clear()
        for (line in lines) {
            val parts = line.split(' ')
            if (parts.size != 3) continue
            val at = parts[1].toLongOrNull() ?: continue
            val text = runCatching { String(Base64.getDecoder().decode(parts[2])) }.getOrNull() ?: continue
            clips.add(Clip(text, at, pinned = parts[0] == "1"))
        }
    }

    companion object {
        const val KEEP_MS = 60 * 60 * 1000L
        const val FRESH_MS = 2 * 60 * 1000L
        const val MAX_RECENT = 10
        const val MAX_PINNED = 10
        // Room for a whole note.
        const val MAX_LENGTH = 50_000
    }
}
