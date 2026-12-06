package example.hq.spike.voice

import android.graphics.Bitmap
import java.io.ByteArrayOutputStream

/**
 * A shrunk picture of the screen under the sheet, as a JPEG. It lives in memory only, until the sheet closes or the next press,
 * and leaves the phone only as the question's attachment, to the HQ the owner already talks to.
 */
class ScreenPicture(val jpeg: ByteArray, val app: String, val at: Long)

/** What may be kept of a screen's picture and how it is shrunk. Pure where it can be, so a test can pin each rule. */
object ScreenPictureRules {
    /** The longer side after shrinking. A phone screen at this size still shows a title and a paragraph of small text. */
    const val MAX_SIDE = 1_600
    const val QUALITY = 70
    /** The most bytes one picture may weigh before it is dropped instead of sent over a thin connection. */
    const val MAX_BYTES = 800_000

    /** Banking, money, password and lock-screen apps are never pictured, the same words that keep their address and text off. An app that did not say which it is is not pictured either. */
    fun allowed(pkg: String?, own: String): Boolean = !pkg.isNullOrBlank() && !ScreenContextRules.denied(pkg, own)

    /** The size after shrinking so the longer side is at most [MAX_SIDE]; never larger than the original. */
    fun size(width: Int, height: Int): Pair<Int, Int> {
        val longer = maxOf(width, height)
        if (longer <= MAX_SIDE || width <= 0 || height <= 0) return width to height
        val scale = MAX_SIDE.toDouble() / longer
        return maxOf(1, Math.round(width * scale).toInt()) to maxOf(1, Math.round(height * scale).toInt())
    }

    /** The JPEG of [shot] shrunk to [size], or null when it cannot be made or is still too heavy. The bitmap is not recycled here. */
    fun encode(shot: Bitmap): ByteArray? = try {
        val soft = if (shot.config == Bitmap.Config.HARDWARE) shot.copy(Bitmap.Config.ARGB_8888, false) else shot
        val (w, h) = size(soft.width, soft.height)
        val scaled = if (w == soft.width && h == soft.height) soft else Bitmap.createScaledBitmap(soft, w, h, true)
        val out = ByteArrayOutputStream()
        val ok = scaled.compress(Bitmap.CompressFormat.JPEG, QUALITY, out)
        if (scaled !== soft) scaled.recycle()
        if (soft !== shot) soft.recycle()
        out.toByteArray().takeIf { ok && it.size <= MAX_BYTES }
    } catch (e: RuntimeException) {
        null
    } catch (e: OutOfMemoryError) {
        null
    }
}
