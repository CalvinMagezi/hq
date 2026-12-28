package example.hq.spike.ui.chat.blocks

import android.graphics.Bitmap
import androidx.compose.foundation.Image
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.HqServices
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.boardCount
import example.hq.spike.data.boardPicture
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/** The most pixels across a board is read at where it sits in the note; the full screen reads it larger. */
private const val INLINE_WIDTH = 1080

private sealed interface Drawn<out T> {
    data object Waiting : Drawn<Nothing>
    data object Failed : Drawn<Nothing>
    data class Got<T>(val value: T) : Drawn<T>
}

/** The boards of the canvas note at [path], as HQ draws them, one under another. A tap opens a board full screen. */
@Composable
fun CanvasBoards(path: String) {
    val client = HqServices.get(LocalContext.current).client
    val show = LocalShowPicture.current
    val version = LocalBlocksRevision.current?.intValue
    var attempt by remember(path) { mutableIntStateOf(0) }
    val count by produceState<Drawn<Int>>(Drawn.Waiting, path, version, attempt) {
        value = try {
            client.boardCount(path).let { if (it > 0) Drawn.Got(it) else Drawn.Failed }
        } catch (e: HqUnavailable) {
            Drawn.Failed
        }
    }
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        when (val c = count) {
            Drawn.Waiting -> Waiting()
            Drawn.Failed -> Box(Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.Button) { attempt++ }, contentAlignment = Alignment.CenterStart) {
                Text(stringResource(R.string.canvas_draw_failed), style = HqType.BodySm, color = Mts.BrandBlue)
            }
            is Drawn.Got -> {
                repeat(c.value) { i -> Board(path, i + 1, c.value, version) { show(PictureSource.Board(path, i + 1)) } }
                Text(stringResource(R.string.canvas_tap_to_zoom), style = HqType.Caption, color = Mts.InkMuted)
            }
        }
    }
}

@Composable
private fun Board(path: String, n: Int, count: Int, version: Int?, onOpen: () -> Unit) {
    val context = LocalContext.current
    val picture by produceState<Bitmap?>(null, path, n, version) {
        val client = HqServices.get(context).client
        value = fetchPicture(context.cacheDir, { w, _ -> minOf(1f, INLINE_WIDTH.toFloat() / w) }) { client.boardPicture(path, n, it) }
    }
    val shown = picture ?: return Waiting()
    val image = remember(shown) { shown.asImageBitmap() }
    val corners = RoundedCornerShape(12.dp)
    Image(
        image, stringResource(R.string.picture_board, n, count),
        Modifier.fillMaxWidth().clip(corners).border(1.dp, Mts.Hairline, corners).clickable(role = Role.Button, onClick = onOpen),
        contentScale = ContentScale.FillWidth,
    )
}

@Composable
private fun Waiting() {
    Box(Modifier.fillMaxWidth().padding(vertical = 24.dp), contentAlignment = Alignment.Center) { example.hq.spike.ui.chat.Spinner(24) }
}
