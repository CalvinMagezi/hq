package example.hq.spike.data

import android.content.ClipData
import android.os.PersistableBundle
import example.hq.spike.ui.chat.SecretGuard

/** Text for the clipboard. Words that hold a key or a password are marked, so Android and keyboards keep them out of previews and history. */
object Clip {
    /** `ClipDescription.EXTRA_IS_SENSITIVE`, spelled out because older Android versions read it too. */
    private const val SENSITIVE = "android.content.extra.IS_SENSITIVE"

    fun of(label: String, text: String, secret: Boolean = SecretGuard.find(text) != null): ClipData =
        ClipData.newPlainText(label, text).apply {
            if (secret) description.extras = PersistableBundle().apply { putBoolean(SENSITIVE, true) }
        }

    fun sensitive(clip: ClipData): Boolean = clip.description.extras?.getBoolean(SENSITIVE) == true
}
