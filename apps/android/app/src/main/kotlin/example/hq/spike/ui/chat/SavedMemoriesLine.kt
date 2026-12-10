package example.hq.spike.ui.chat

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.HqServices
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.Instants
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import java.time.Duration
import java.time.Instant
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONObject

/** What HQ saved on its own while answering one message, asked of `/api/memory/saved` and forgotten through `/api/memory/{id}/forget`. */
object SavedMemories {
    data class Saved(val id: Long, val summary: String)

    /** A reply this old is not asked about: the line is for what HQ just saved, and an old chat should not make a request per reply. */
    const val DAYS = 3L

    /** HQ writes a memory just after the reply shows, so the line asks again for this long. */
    const val WATCH_SECONDS = 60L
    const val WATCH_EVERY_MS = 5_000L

    fun path(turn: String): String = "/api/memory/saved?turn=${java.net.URLEncoder.encode(turn, "UTF-8")}"

    fun forgetPath(id: Long): String = "/api/memory/$id/forget"

    /** What HQ last said it saved per reply. Only an older reply is read from here: a new one keeps asking, because HQ writes its memories a moment after the reply. */
    val known = RowCache<List<Saved>>(ttlMs = 5 * 60_000L)

    /** The memories in the answer; an entry without an id or words is dropped, so a bad row shows no line. */
    fun parse(answer: JSONObject): List<Saved> {
        val rows = answer.optJSONArray("saved") ?: return emptyList()
        return (0 until rows.length()).mapNotNull { i ->
            val o = rows.optJSONObject(i) ?: return@mapNotNull null
            val summary = o.optString("summary", "").trim()
            if (!o.has("id") || summary.isEmpty()) null else Saved(o.optLong("id"), summary)
        }
    }

    /** A reply that just finished in this session has no saved time yet and counts as new. */
    fun wanted(createdAt: String, now: Instant = Instant.now()): Boolean {
        val at = Instants.parse(createdAt) ?: return true
        return Duration.between(at, now) < Duration.ofDays(DAYS)
    }

    fun fresh(createdAt: String, now: Instant = Instant.now()): Boolean {
        val at = Instants.parse(createdAt) ?: return true
        return Duration.between(at, now) < Duration.ofSeconds(WATCH_SECONDS)
    }
}

/**
 * "HQ saved: ...  Forget", under a reply HQ learned something from on its own. One quiet line per memory, no push. What the owner asked HQ
 * to remember is not listed (it already shows as a step). Forget deletes the memory for good, and HQ will not save the same words again.
 */
@Composable
fun SavedMemoriesLine(turn: String, createdAt: String, modifier: Modifier = Modifier) {
    if (!SavedMemories.wanted(createdAt)) return
    val context = LocalContext.current
    val client = remember { HqServices.get(context).client }
    var saved by remember(turn) { mutableStateOf<List<SavedMemories.Saved>>(if (SavedMemories.fresh(createdAt)) emptyList() else SavedMemories.known.last(turn).orEmpty()) }
    LaunchedEffect(turn) {
        if (!SavedMemories.fresh(createdAt) && SavedMemories.known.fresh(turn) != null) return@LaunchedEffect
        val tries = if (SavedMemories.fresh(createdAt)) (SavedMemories.WATCH_SECONDS * 1000 / SavedMemories.WATCH_EVERY_MS).toInt() else 1
        repeat(tries) {
            saved = try { SavedMemories.parse(client.json(SavedMemories.path(turn))).also { SavedMemories.known.put(turn, it) } } catch (e: HqUnavailable) { emptyList() }
            if (saved.isNotEmpty()) return@LaunchedEffect
            delay(SavedMemories.WATCH_EVERY_MS)
        }
    }
    if (saved.isEmpty()) return
    Column(modifier.fillMaxWidth()) { saved.forEach { SavedLine(it) { SavedMemories.known.forget(turn) } } }
}

@Composable
private fun SavedLine(memory: SavedMemories.Saved, onForgotten: () -> Unit) {
    val context = LocalContext.current
    val client = remember { HqServices.get(context).client }
    val scope = rememberCoroutineScope()
    var said by remember(memory.id) { mutableStateOf<String?>(null) }
    var busy by remember(memory.id) { mutableStateOf(false) }
    // HQ could not be reached: the line says so and keeps Forget, so the press can be tried again.
    var failed by remember(memory.id) { mutableStateOf(false) }
    val label = stringResource(R.string.chat_saved_forget_label)
    Row(Modifier.fillMaxWidth().padding(top = 4.dp), horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(said ?: if (failed) stringResource(R.string.chat_saved_failed) else stringResource(R.string.chat_saved, memory.summary), style = HqType.Caption, color = Mts.InkMuted, modifier = Modifier.weight(1f, fill = false))
        if (said == null) {
            Text(
                stringResource(R.string.chat_saved_forget),
                style = HqType.BodySmBold, color = Mts.BrandBlue,
                modifier = Modifier.defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                    .semantics { contentDescription = label }
                    .clickable(enabled = !busy, role = Role.Button) {
                        busy = true
                        failed = false
                        scope.launch {
                            said = try {
                                client.postJson(SavedMemories.forgetPath(memory.id))
                                onForgotten()
                                context.getString(R.string.chat_saved_forgotten)
                            } catch (e: HqUnavailable) {
                                failed = true
                                null
                            }
                            busy = false
                        }
                    }
                    .padding(horizontal = 8.dp, vertical = 14.dp),
            )
        }
    }
}
