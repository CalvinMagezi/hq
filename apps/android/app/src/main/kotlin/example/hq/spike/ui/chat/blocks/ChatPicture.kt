package example.hq.spike.ui.chat.blocks

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.os.Build
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.border
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import example.hq.spike.data.HqServices
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.download
import example.hq.spike.ui.theme.Mts
import java.io.File
import java.io.IOException
import java.security.MessageDigest
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** A photo sent or made in a chat is drawn as itself, not as a file with a name. */
object ChatPictures {
    private val TYPES = setOf("jpg", "jpeg", "png", "webp", "gif", "heic", "heif")

    /** A larger file stays a card, and is fetched only when it is opened. */
    const val MAX_BYTES = 16L * 1024 * 1024

    /** The most pixels a picture is kept at. A chat shows it about this wide on a phone. */
    const val MAX_WIDTH = 720
    const val MAX_HEIGHT = 1440

    /** Very wide or very tall pictures are cut to these shapes in the chat; a tap shows all of it. */
    private const val TALLEST = 0.6f
    private const val WIDEST = 2f

    fun shows(file: Attachment): Boolean = file.name.substringAfterLast('.', "").lowercase() in TYPES && file.size <= MAX_BYTES

    fun shape(width: Int, height: Int): Float = (width.toFloat() / height.coerceAtLeast(1)).coerceIn(TALLEST, WIDEST)

    /** The share of its size a picture is read at: never larger than it is, never past either bound. */
    fun scale(width: Int, height: Int): Float = minOf(1f, MAX_WIDTH.toFloat() / width, MAX_HEIGHT.toFloat() / height)

    internal val held = object : android.util.LruCache<String, Bitmap>((Runtime.getRuntime().maxMemory() / 16).coerceAtMost(24L * 1024 * 1024).toInt()) {
        override fun sizeOf(key: String, value: Bitmap): Int = value.byteCount
    }

    /** The name the small copy of the file at [path] is kept under on this phone. */
    fun keptName(path: String): String = MessageDigest.getInstance("SHA-256").digest(path.toByteArray()).joinToString("") { "%02x".format(it) }
}

/**
 * The photo turned the way it was taken, read at [share] of its size (at most 1). Before Android 9 the camera's turn is not read,
 * so such a picture can show sideways.
 */
internal fun decodeUpright(file: File, share: (width: Int, height: Int) -> Float = ChatPictures::scale): Bitmap? {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
        try {
            return ImageDecoder.decodeBitmap(ImageDecoder.createSource(file)) { decoder, info, _ ->
                val scale = share(info.size.width, info.size.height)
                decoder.setTargetSize((info.size.width * scale).toInt().coerceAtLeast(1), (info.size.height * scale).toInt().coerceAtLeast(1))
                // A bitmap held only by the graphics chip cannot be written back to disk.
                decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            }
        } catch (e: IOException) {
            // What the newer reader refuses, the older one is asked for.
        }
    }
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeFile(file.path, bounds)
    var sample = 1
    val most = share(bounds.outWidth.coerceAtLeast(1), bounds.outHeight.coerceAtLeast(1))
    while (1f / sample > most) sample *= 2
    return BitmapFactory.decodeFile(file.path, BitmapFactory.Options().apply { inSampleSize = sample })
}

/** The small copy from this phone, or else the file from hq, made small and kept. Null when it cannot be fetched or read. */
internal suspend fun loadPicture(cache: File, path: String, fetch: suspend (String, File) -> Unit): Bitmap? = withContext(Dispatchers.IO) {
    try {
        val dir = File(cache, "chat-thumbs").apply { mkdirs() }
        val kept = File(dir, ChatPictures.keptName(path))
        if (kept.exists()) BitmapFactory.decodeFile(kept.path)?.let { return@withContext it }
        val whole = File.createTempFile("whole", null, dir)
        try {
            fetch(path, whole)
            decodeUpright(whole)?.also { small ->
                val part = File.createTempFile("small", null, dir)
                part.outputStream().use { small.compress(if (small.hasAlpha()) Bitmap.CompressFormat.PNG else Bitmap.CompressFormat.JPEG, 85, it) }
                if (!part.renameTo(kept)) part.delete()
            }
        } finally {
            whole.delete()
        }
    } catch (e: HqUnavailable) {
        null
    } catch (e: IOException) {
        null
    }
}

/**
 * A picture attached to a message, with a tap to open it. Until it is here, if it cannot be fetched, and for any other kind of file,
 * the file's card stands in. [onHold] is the press and hold on the picture, for a message that is nothing but its picture.
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun AttachedFile(file: Attachment, onOpen: () -> Unit, modifier: Modifier = Modifier, onExport: (String) -> Unit = {}, onHold: (() -> Unit)? = null) {
    if (!ChatPictures.shows(file)) {
        FileCardView(file, onOpen, modifier, onExport)
        return
    }
    val context = LocalContext.current
    val picture by key(file.path) {
        produceState(ChatPictures.held.get(file.path)) {
            if (value == null) value = loadPicture(context.cacheDir, file.path) { from, to -> HqServices.get(context).client.download(from, to) }
                ?.also { ChatPictures.held.put(file.path, it) }
        }
    }
    val shown = picture
    if (shown == null) {
        FileCardView(file, onOpen, modifier, onExport)
        return
    }
    val image = remember(shown) { shown.asImageBitmap() }
    val corners = RoundedCornerShape(16.dp)
    Image(
        image, "Open ${file.name}",
        modifier.heightIn(max = 280.dp).aspectRatio(ChatPictures.shape(shown.width, shown.height)).clip(corners).border(1.dp, Mts.Hairline, corners)
            .combinedClickable(role = Role.Button, onClickLabel = "Open ${file.name}", onLongClick = onHold, onClick = onOpen),
        contentScale = ContentScale.Crop,
    )
}
