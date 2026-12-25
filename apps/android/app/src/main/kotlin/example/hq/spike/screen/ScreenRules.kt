package example.hq.spike.screen

import example.hq.spike.voice.ScreenContextRules

/** Why a request from HQ was not done. [code] is the one HQ's side knows (hq-tools `phone_app`). */
class ScreenRefusal(val code: String, message: String) : Exception(message)

/** What the screen service may do, as pure functions so they are tested without a phone. */
object ScreenRules {
    /** Keys that leave an app. They are always let through, so HQ can get out of one it may not touch. */
    private val LEAVING = setOf("back", "homescreen", "recents", "wake")

    /** Largest picture sent, matching hq-screen's `MAX_JPEG_BYTES`. */
    const val MAX_JPEG_BYTES = 600_000

    fun leaves(op: String, key: String?): Boolean = op == "key" && key in LEAVING

    /**
     * Whether a request that is not the owner's own may see or touch what is on the screen now. [front] is the package of every
     * window that can be read; [locked] is the lock screen. Throws a [ScreenRefusal] when it may not.
     */
    fun allow(owner: Boolean, locked: Boolean, front: Collection<String>, own: String) {
        if (owner) return
        if (locked) throw ScreenRefusal("screen_denied", "The phone is locked and HQ cannot unlock it. Ask the owner.")
        if (front.isEmpty()) {
            throw ScreenRefusal("screen_denied", "HQ cannot tell which app is on the phone. Press homescreen and look again.")
        }
        if (front.any { ScreenContextRules.deniedToDrive(it, own) }) {
            throw ScreenRefusal(
                "screen_denied",
                "HQ keeps out of money, password and code apps, and HQ's own app, on this phone. The owner can use them from the Screens page; press homescreen to carry on.",
            )
        }
    }

    /** Text in a field with the cursor or selection from [start] to [end]. */
    data class Field(val text: String, val start: Int, val end: Int = start)

    private fun sane(f: Field): Field {
        val a = f.start.coerceIn(0, f.text.length)
        val b = f.end.coerceIn(0, f.text.length)
        return Field(f.text, minOf(a, b), maxOf(a, b))
    }

    /** [typed] put where the cursor is, in place of anything selected. */
    fun insert(field: Field, typed: String): Field {
        val f = sane(field)
        return Field(f.text.substring(0, f.start) + typed + f.text.substring(f.end), f.start + typed.length)
    }

    /** What one editing key does to a field, for Android versions with no way to send the key itself. Null when it does nothing to text. */
    fun edit(field: Field, key: String): Field? {
        val f = sane(field)
        val selected = f.end > f.start
        // A step is a whole character, also one that Java keeps as two.
        fun back(at: Int) = if (at <= 0) 0 else f.text.offsetByCodePoints(at, -1)
        fun on(at: Int) = if (at >= f.text.length) f.text.length else f.text.offsetByCodePoints(at, 1)
        return when (key) {
            "backspace" -> insert(if (selected) f else Field(f.text, back(f.start), f.start), "")
            "delete" -> insert(if (selected) f else Field(f.text, f.start, on(f.start)), "")
            "left" -> Field(f.text, if (selected) f.start else back(f.start))
            "right" -> Field(f.text, if (selected) f.end else on(f.end))
            "home" -> Field(f.text, 0)
            "end" -> Field(f.text, f.text.length)
            "select_all" -> Field(f.text, 0, f.text.length)
            else -> null
        }
    }
}
