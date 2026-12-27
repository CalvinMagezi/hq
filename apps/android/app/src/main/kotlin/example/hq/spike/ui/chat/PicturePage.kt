package example.hq.spike.ui.chat

import android.graphics.Bitmap
import androidx.compose.foundation.Image
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.testTag
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.toSize
import example.hq.spike.R
import example.hq.spike.data.HqServices
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.Boards
import example.hq.spike.data.boardModel
import example.hq.spike.data.boards
import example.hq.spike.data.boardPicture
import example.hq.spike.data.download
import example.hq.spike.ui.chat.blocks.Attachment
import example.hq.spike.ui.chat.blocks.IconAction
import example.hq.spike.ui.chat.blocks.PictureSource
import example.hq.spike.ui.chat.blocks.fetchPicture
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import java.io.File
import kotlin.math.roundToInt
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** A picture is read no larger than this: a longer side or more dots than a low-end phone can hold and draw. */
private const val MAX_SIDE = 4096f
private const val MAX_DOTS = 12_000_000f

internal fun fullShare(width: Int, height: Int): Float =
    minOf(1f, MAX_SIDE / maxOf(width, height), kotlin.math.sqrt(MAX_DOTS / (width.toFloat() * height)))

const val PICTURE_TAG = "full-picture"

private sealed interface Loaded {
    data object Waiting : Loaded
    data object Failed : Loaded
    data class Got(val picture: Bitmap) : Loaded
}

/**
 * A picture or a canvas board over the whole screen: pinch or double tap to zoom, drag to move. A file can still be handed to
 * another app, and a canvas with several boards steps between them.
 */
@Composable
fun PicturePage(source: PictureSource, onBack: () -> Unit, onOpenOutside: (Attachment) -> Unit) {
    val context = LocalContext.current
    val client = HqServices.get(context).client
    var n by rememberSaveable(source) { mutableIntStateOf((source as? PictureSource.Board)?.n ?: 1) }
    val boards by produceState(Boards(0, emptySet()), source) {
        if (source is PictureSource.Board) value = try { client.boards(source.note) } catch (e: HqUnavailable) { value }
    }
    val count = boards.shown
    var turning by rememberSaveable(source, n) { mutableStateOf(false) }
    var attempt by remember(source) { mutableIntStateOf(0) }
    val title = when (source) {
        is PictureSource.VaultFile -> source.file.name.substringBeforeLast('.')
        is PictureSource.Board -> source.note.substringAfterLast('/').removeSuffix(".md")
        is PictureSource.OnPhone -> source.name.substringBeforeLast('.')
    }
    PageFrame(title, onBack, trailing = {
        if (source is PictureSource.VaultFile) IconAction(HqIcons.External, stringResource(R.string.picture_open_outside), iconSize = 24.dp) { onOpenOutside(source.file) }
    }) {
        Column(Modifier.fillMaxSize()) {
            Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
                if (turning && source is PictureSource.Board) key(source, n) { TurnedModel(source.note, n) }
                else key(source, n, attempt) {
                    val loaded by produceState<Loaded>(Loaded.Waiting) {
                        val picture = fetchPicture(context.cacheDir, ::fullShare) { dest ->
                            when (source) {
                                is PictureSource.VaultFile -> client.download(source.file.path, dest)
                                is PictureSource.Board -> client.boardPicture(source.note, n, dest)
                                is PictureSource.OnPhone -> File(source.path).copyTo(dest, overwrite = true)
                            }
                        }
                        value = if (picture == null) Loaded.Failed else Loaded.Got(picture)
                    }
                    when (val l = loaded) {
                        Loaded.Waiting -> Spinner(32)
                        Loaded.Failed -> Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button) { attempt++ }, contentAlignment = Alignment.Center) {
                            Text(stringResource(R.string.picture_failed), style = HqType.Body, color = Mts.BrandBlue)
                        }
                        is Loaded.Got -> Zoomable(l.picture, title)
                    }
                }
            }
            if (n in boards.models) Box(Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.Button) { turning = !turning }, contentAlignment = Alignment.Center) {
                Text(stringResource(if (turning) R.string.pages_turn_stop else R.string.pages_turn), style = HqType.Body, color = Mts.BrandBlue)
            }
            if (count > 1) Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.Center, verticalAlignment = Alignment.CenterVertically) {
                IconAction(HqIcons.ArrowBack, stringResource(R.string.picture_previous), iconSize = 24.dp) { n = if (n > 1) n - 1 else count }
                Text(stringResource(R.string.picture_board, n, count), style = HqType.BodySm, color = Mts.Ink)
                IconAction(HqIcons.ChevronRight, stringResource(R.string.picture_next), iconSize = 24.dp) { n = if (n < count) n + 1 else 1 }
            }
        }
    }
}

/** The model on board [n], fetched when the owner asks to turn it. */
@Composable
private fun TurnedModel(note: String, n: Int) {
    val context = LocalContext.current
    val client = HqServices.get(context).client
    var failed by remember { mutableStateOf(false) }
    val mesh by produceState<ByteArray?>(null) {
        val file = File.createTempFile("model", ".mesh", context.cacheDir)
        try {
            client.boardModel(note, n, file)
            value = withContext(Dispatchers.IO) { file.readBytes() }
        } catch (e: HqUnavailable) {
            failed = true
        } finally {
            file.delete()
        }
    }
    val got = mesh
    when {
        failed -> Text(stringResource(R.string.pages_turn_failed), style = HqType.Body, color = Mts.InkMuted)
        got == null -> Spinner(32)
        else -> ModelView(got, stringResource(R.string.pages_turn_drag)) { failed = true }
    }
}

@Composable
internal fun Zoomable(picture: Bitmap, description: String) {
    val image = remember(picture) { picture.asImageBitmap() }
    var view by remember { mutableStateOf(Size.Zero) }
    var zoom by remember(picture) { mutableStateOf(Zoom()) }
    val dots = Size(picture.width.toFloat(), picture.height.toFloat())

    fun fromMiddle(at: Offset) = at - Offset(view.width / 2f, view.height / 2f)

    Box(
        Modifier.fillMaxSize().clipToBounds().onSizeChanged { view = it.toSize(); zoom = Zoom() }
            .pointerInput(picture) {
                detectTapGestures(onDoubleTap = { at ->
                    if (view.minDimension > 0f) Zoom.fit(dots, view).let { zoom = zoom.doubleTap(fromMiddle(at), Zoom.most(dots, it), it, view) }
                })
            }
            .pointerInput(picture) {
                detectTransformGestures { at, pan, factor, _ ->
                    if (view.minDimension > 0f) Zoom.fit(dots, view).let { zoom = zoom.gesture(fromMiddle(at), pan, factor, Zoom.most(dots, it), it, view) }
                }
            }
            .semantics { testTag = PICTURE_TAG; stateDescription = "${(zoom.scale * 100).roundToInt()}%" },
    ) {
        Image(
            image, description,
            Modifier.fillMaxSize().graphicsLayer {
                scaleX = zoom.scale
                scaleY = zoom.scale
                translationX = zoom.move.x
                translationY = zoom.move.y
            },
            contentScale = ContentScale.Fit, filterQuality = FilterQuality.Medium,
        )
    }
}
