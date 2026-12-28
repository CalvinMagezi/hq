package example.hq.spike.ui.webhost

import android.content.ClipboardManager
import android.content.Context
import android.webkit.JavascriptInterface
import example.hq.spike.data.Clip
import example.hq.spike.ui.chat.SecretGuard

/**
 * The clipboard as the Send page reaches it: it writes, and never reads. A browser's own copy cannot say that a text is a password, so
 * Android and keyboards would keep it in their history.
 */
class PhoneClipboard(private val context: Context) {
    @JavascriptInterface
    fun copy(text: String, secret: Boolean): Boolean = runCatching {
        val manager = context.getSystemService(ClipboardManager::class.java)
        manager.setPrimaryClip(Clip.of(LABEL, text, secret = secret || SecretGuard.find(text) != null))
    }.isSuccess

    companion object {
        /** The name the page looks for (`lib/sentApi.ts`). */
        const val NAME = "HQClipboard"
        private const val LABEL = "HQ"
    }
}
