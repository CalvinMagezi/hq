package example.hq.spike.ui.chat

import android.graphics.BitmapFactory
import android.util.Base64
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.HqServices
import example.hq.spike.data.HqUnavailable
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.io.InputStream
import org.json.JSONException

private sealed interface SignState {
    data object Loading : SignState
    data object Unreadable : SignState
    data object Draw : SignState
    data class Saved(val signature: SavedSignature) : SignState
}

/** Dark ink on white paper in either theme, as it reads on a form. */
private val Paper = Color.White
private val Ink = Color.Black
private val CardShape = RoundedCornerShape(16.dp)
private val PaperShape = RoundedCornerShape(12.dp)

/** The signature pad under a reply: draw it or give a photo of it once, and HQ signs forms with it when asked. */
@Composable
fun SignatureCardHost(modifier: Modifier = Modifier) {
    val context = LocalContext.current
    val client = remember { HqServices.get(context).client }
    val scope = rememberCoroutineScope()
    var state by remember { mutableStateOf<SignState>(SignState.Loading) }
    var busy by remember { mutableStateOf(false) }
    var problem by remember { mutableStateOf<String?>(null) }
    val strokes = remember { mutableStateListOf<List<PadPoint>>() }
    val unreadablePhoto = stringResource(R.string.signature_card_no_photo)

    fun shown(signature: SavedSignature?) = if (signature == null) SignState.Draw else SignState.Saved(signature)

    suspend fun read() {
        state = try {
            shown(SignaturePad.parse(client.json(SignaturePad.PATH)))
        } catch (e: HqUnavailable) {
            SignState.Unreadable
        } catch (e: JSONException) {
            SignState.Unreadable
        }
    }
    LaunchedEffect(Unit) { read() }

    fun send(work: suspend () -> SavedSignature?) {
        busy = true
        problem = null
        scope.launch {
            try {
                state = shown(work())
                strokes.clear()
            } catch (e: IOException) {
                problem = e.message.orEmpty()
            } catch (e: JSONException) {
                problem = e.message.orEmpty()
            } catch (e: SecurityException) {
                problem = unreadablePhoto
            } finally {
                busy = false
            }
        }
    }

    val pick = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri ->
        if (uri != null) send {
            val mime = context.contentResolver.getType(uri) ?: "image/jpeg"
            // One byte over the limit is read, so a picture that is too big is refused by HQ with its own words.
            val bytes = withContext(Dispatchers.IO) { context.contentResolver.openInputStream(uri)?.use { readAtMost(it, SignaturePad.MAX_PHOTO_BYTES + 1) } }
                ?: throw IOException(unreadablePhoto)
            SignaturePad.parse(client.postBytes(SignaturePad.PHOTO_PATH, bytes, mime))
        }
    }

    Column(modifier.fillMaxWidth().clip(CardShape).background(Mts.Surface200).border(1.dp, Mts.Hairline, CardShape).padding(horizontal = 16.dp, vertical = 8.dp)) {
        Text(stringResource(R.string.signature_card_title), style = HqType.BodyBold, color = Mts.Ink, modifier = Modifier.padding(top = 8.dp, bottom = 4.dp))
        when (val s = state) {
            SignState.Loading -> Text(stringResource(R.string.settings_card_loading), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(vertical = 12.dp))
            SignState.Unreadable -> example.hq.spike.ui.shell.NotAnsweringLine(stringResource(R.string.settings_card_unreadable), { state = SignState.Loading; scope.launch { read() } })
            is SignState.Saved -> {
                Text(stringResource(R.string.signature_card_saved), style = HqType.Caption, color = Mts.InkMuted)
                SavedInk(s.signature)
                Actions {
                    Action(stringResource(R.string.signature_card_again), !busy) { state = SignState.Draw }
                    Action(stringResource(R.string.signature_card_remove), !busy) {
                        send {
                            client.deleteAt(SignaturePad.PATH)
                            null
                        }
                    }
                }
            }
            SignState.Draw -> {
                Text(stringResource(R.string.signature_card_how), style = HqType.Caption, color = Mts.InkMuted)
                Pad(strokes, !busy)
                Actions {
                    Action(stringResource(R.string.signature_card_save), !busy && strokes.isNotEmpty()) {
                        val drawn = strokes.toList()
                        send { SignaturePad.parse(client.putJson(SignaturePad.PATH, SignaturePad.body(drawn))) }
                    }
                    Action(stringResource(R.string.signature_card_clear), !busy && strokes.isNotEmpty()) { strokes.clear() }
                    Action(stringResource(R.string.signature_card_photo), !busy) {
                        pick.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly))
                    }
                }
            }
        }
        problem?.let { Text(stringResource(R.string.signature_card_failed, it), style = HqType.Caption, color = Mts.InkMuted, modifier = Modifier.padding(vertical = 4.dp)) }
    }
}

private fun readAtMost(input: InputStream, max: Int): ByteArray {
    val out = ByteArrayOutputStream()
    val buffer = ByteArray(64 * 1024)
    while (out.size() < max) {
        val n = input.read(buffer, 0, minOf(buffer.size, max - out.size()))
        if (n < 0) break
        out.write(buffer, 0, n)
    }
    return out.toByteArray()
}

private fun Modifier.paper() = padding(vertical = 8.dp).widthIn(max = 420.dp).fillMaxWidth().aspectRatio(SignaturePad.WIDTH / SignaturePad.HEIGHT)
    .clip(PaperShape).background(Paper).border(1.dp, Mts.Line, PaperShape)

/** The box to sign in. A touch that starts on it belongs to it, so signing does not scroll the chat. */
@Composable
private fun Pad(strokes: MutableList<List<PadPoint>>, enabled: Boolean) {
    val label = stringResource(R.string.signature_card_pad)
    Canvas(
        Modifier.paper().semantics { contentDescription = label }.pointerInput(enabled) {
            if (!enabled) return@pointerInput
            awaitEachGesture {
                val down = awaitFirstDown()
                down.consume()
                var line = listOf(SignaturePad.point(down.position.x, down.position.y, size.width, size.height))
                strokes.add(line)
                while (true) {
                    val change = awaitPointerEvent().changes.firstOrNull { it.id == down.id } ?: break
                    if (!change.pressed) break
                    change.consume()
                    line = line + SignaturePad.point(change.position.x, change.position.y, size.width, size.height)
                    if (strokes.isNotEmpty()) strokes[strokes.lastIndex] = line
                }
            }
        },
    ) {
        ink(strokes, floatArrayOf(0f, 0f, SignaturePad.WIDTH, SignaturePad.HEIGHT))
    }
}

/** Draws [strokes] so that [box] (left, top, width, height in pad units) fits the canvas, centred. */
private fun DrawScope.ink(strokes: List<List<PadPoint>>, box: FloatArray) {
    val scale = minOf(size.width / box[2], size.height / box[3])
    val dx = (size.width - box[2] * scale) / 2 - box[0] * scale
    val dy = (size.height - box[3] * scale) / 2 - box[1] * scale
    fun at(p: PadPoint) = Offset(p.x * scale + dx, p.y * scale + dy)
    val pen = Stroke(width = 2.5.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round)
    strokes.forEach { line ->
        val first = line.firstOrNull() ?: return@forEach
        if (line.size == 1) {
            drawCircle(Ink, radius = pen.width / 2, center = at(first))
            return@forEach
        }
        val path = Path()
        at(first).let { path.moveTo(it.x, it.y) }
        line.drop(1).forEach { p -> at(p).let { path.lineTo(it.x, it.y) } }
        drawPath(path, Ink, style = pen)
    }
}

@Composable
private fun SavedInk(signature: SavedSignature) {
    val label = stringResource(R.string.signature_card_picture)
    when (signature) {
        is SavedSignature.Strokes -> Canvas(Modifier.paper().semantics { contentDescription = label }) {
            ink(signature.strokes, SignaturePad.inkBox(signature.strokes))
        }
        is SavedSignature.Picture -> {
            val bitmap = remember(signature.png) {
                runCatching { Base64.decode(signature.png, Base64.DEFAULT).let { BitmapFactory.decodeByteArray(it, 0, it.size) } }.getOrNull()?.asImageBitmap()
            }
            bitmap?.let { Image(it, label, Modifier.paper().padding(8.dp)) }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Actions(content: @Composable () -> Unit) {
    FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(20.dp)) { content() }
}

@Composable
private fun Action(text: String, enabled: Boolean, onClick: () -> Unit) {
    Text(
        text,
        style = HqType.BodySmBold,
        color = if (enabled) Mts.BrandBlue else Mts.InkMuted,
        modifier = Modifier.defaultMinSize(minHeight = 48.dp).clickable(enabled = enabled, role = Role.Button, onClick = onClick).padding(vertical = 14.dp),
    )
}
