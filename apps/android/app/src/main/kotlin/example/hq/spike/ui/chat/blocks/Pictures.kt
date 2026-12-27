package example.hq.spike.ui.chat.blocks

import android.graphics.Bitmap
import android.webkit.MimeTypeMap
import androidx.compose.runtime.staticCompositionLocalOf
import example.hq.spike.data.HqUnavailable
import java.io.File
import java.io.IOException
import java.net.URLDecoder
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** What the full screen shows: a picture file in the vault or on the phone, or board [Board.n] (from 1) of a canvas note. */
sealed interface PictureSource {
    data class VaultFile(val file: Attachment) : PictureSource
    data class Board(val note: String, val n: Int) : PictureSource
    /** A picture already on the phone, such as one an export just made. */
    data class OnPhone(val path: String, val name: String) : PictureSource
}

/** Opens the full screen from anywhere a picture is drawn. */
val LocalShowPicture = staticCompositionLocalOf<(PictureSource) -> Unit> { {} }

/** Which files and links are pictures the app shows itself. A GIF is left to the gallery, which plays it. */
object Pictures {
    private val TYPES = setOf("jpg", "jpeg", "png", "webp", "heic", "heif")
    private const val ASSET = "/api/vault-asset?path="
    private val SCHEME = Regex("^(vault|note|sandbox):/*", RegexOption.IGNORE_CASE)

    fun isPicture(name: String): Boolean = name.substringAfterLast('.', "").lowercase() in TYPES

    /** The vault path of a picture a link names, or null for any other link. A model links a file it made in several ways. */
    fun fromLink(href: String): String? {
        var h = href.trim()
        if (h.startsWith(ASSET)) h = h.removePrefix(ASSET).substringBefore('&') else h = h.replaceFirst(SCHEME, "")
        if (h.contains("://")) return null
        val path = try { URLDecoder.decode(h.replace("+", "%2B"), "UTF-8") } catch (e: IllegalArgumentException) { h }
        return NoteRefs.sanitize(path)?.takeIf { isPicture(it) && ':' !in it.substringBefore('/') }
    }

    /** A file known only by its path, as a link gives it. */
    fun at(path: String): Attachment {
        val name = path.substringAfterLast('/')
        val mime = MimeTypeMap.getSingleton().getMimeTypeFromExtension(name.substringAfterLast('.').lowercase())
        return Attachment(name, path, mime.orEmpty(), 0)
    }
}

/** Gets a picture with [fetch] into a file that is deleted again, and reads it at [share] of its size. Null when it cannot be had or read. */
internal suspend fun fetchPicture(cache: File, share: (Int, Int) -> Float, fetch: suspend (File) -> Unit): Bitmap? = withContext(Dispatchers.IO) {
    var whole: File? = null
    try {
        val dir = File(cache, "pictures").apply { mkdirs() }
        val file = File.createTempFile("whole", null, dir).also { whole = it }
        fetch(file)
        decodeUpright(file, share)
    } catch (e: HqUnavailable) {
        null
    } catch (e: IOException) {
        null
    } catch (e: OutOfMemoryError) {
        null
    } finally {
        whole?.delete()
    }
}
