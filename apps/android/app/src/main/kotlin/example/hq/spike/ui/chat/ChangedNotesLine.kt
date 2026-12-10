package example.hq.spike.ui.chat

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.ChangedNotes
import example.hq.spike.data.HqServices
import example.hq.spike.data.HqUnavailable
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import kotlinx.coroutines.launch
import org.json.JSONObject

/** The one Undo for a reply: what HQ changed in a turn, asked of and taken back through `/api/turn/undo`. */
object TurnUndo {
    fun path(turn: String): String = "/api/turn/undo?message_id=${java.net.URLEncoder.encode(turn, "UTF-8")}"

    /** How many notes Undo would take back right now (`undoable` in the status answer); 0 when the answer is off the contract. */
    fun undoable(status: JSONObject): Int = status.optInt("undoable", 0).coerceAtLeast(0)

    fun body(turn: String): JSONObject = JSONObject().put("message_id", turn)

    /** What HQ last said Undo would take back, per reply, so a row scrolled back into view does not ask again at once. */
    val known = RowCache<Int>(ttlMs = 60_000)

    /**
     * What one press did: notes put back, notes sent to the Trash (made by HQ), topic moves undone, cleared items brought back, and
     * everything left as it was.
     */
    data class Result(val putBack: Int, val removed: Int, val left: Int, val topics: Int = 0, val restored: Int = 0) {
        val undone: Int get() = putBack + removed + topics + restored
    }

    fun result(answer: JSONObject): Result {
        fun n(key: String) = answer.optInt(key, 0).coerceAtLeast(0)
        return Result(n("put_back"), n("removed"), n("left"), n("topics"), n("restored"))
    }

    enum class Line { All, Some, Nothing }

    fun line(r: Result): Line = when {
        r.undone == 0 -> Line.Nothing
        r.left == 0 -> Line.All
        else -> Line.Some
    }
}

/**
 * "HQ changed 3 notes. Undo", under a reply that changed notes. It stays on the reply, unlike the snackbar it replaces, and after a press it
 * says in words what was taken back. HQ judges each note on its own, so a note changed since is left as it is.
 */
@Composable
fun ChangedNotesLine(changed: ChangedNotes, modifier: Modifier = Modifier) {
    val context = LocalContext.current
    val client = remember { HqServices.get(context).client }
    val scope = rememberCoroutineScope()
    var undoable by remember(changed.turn) { mutableIntStateOf(TurnUndo.known.last(changed.turn) ?: 0) }
    var said by remember(changed.turn) { mutableStateOf<String?>(null) }
    var busy by remember(changed.turn) { mutableStateOf(false) }
    // A press HQ could not be reached for says so and keeps Undo, which the line itself invites ("Try again").
    var failed by remember(changed.turn) { mutableStateOf(false) }
    LaunchedEffect(changed.turn) {
        if (TurnUndo.known.fresh(changed.turn) != null) return@LaunchedEffect
        undoable = try { TurnUndo.undoable(client.json(TurnUndo.path(changed.turn))).also { TurnUndo.known.put(changed.turn, it) } } catch (e: HqUnavailable) { 0 }
    }
    val label = stringResource(R.string.chat_changed_undo_label)
    Row(modifier.fillMaxWidth().padding(top = 4.dp), horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(
            said ?: if (failed) stringResource(R.string.chat_changed_failed) else if (changed.items == 0) pluralStringResource(R.plurals.chat_changed_notes, changed.count, changed.count)
            else pluralStringResource(R.plurals.chat_changed_things, changed.count + changed.items, changed.count + changed.items),
            style = HqType.Caption, color = Mts.InkMuted, modifier = Modifier.weight(1f, fill = false),
        )
        if (said == null && undoable > 0) {
            Text(
                stringResource(R.string.chat_changed_undo),
                style = HqType.BodySmBold, color = Mts.BrandBlue,
                modifier = Modifier.defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                    .semantics { contentDescription = label }
                    .clickable(enabled = !busy, role = Role.Button) {
                        busy = true
                        failed = false
                        scope.launch {
                            said = try {
                                val r = TurnUndo.result(client.postJson("/api/turn/undo", TurnUndo.body(changed.turn)))
                                when (TurnUndo.line(r)) {
                                    TurnUndo.Line.Nothing -> context.getString(R.string.chat_changed_nothing)
                                    TurnUndo.Line.All -> context.resources.getQuantityString(
                                        if (changed.items == 0) R.plurals.chat_changed_undone else R.plurals.chat_changed_undone_things, r.undone, r.undone,
                                    )
                                    TurnUndo.Line.Some -> context.getString(
                                        if (changed.items == 0) R.string.chat_changed_undone_some else R.string.chat_changed_undone_some_things, r.undone, r.undone + r.left,
                                    )
                                }
                            } catch (e: HqUnavailable) {
                                failed = true
                                null
                            }
                            // Whatever was taken back, what Undo can do now is not what it could.
                            TurnUndo.known.forget(changed.turn)
                            busy = false
                        }
                    }
                    .padding(horizontal = 8.dp, vertical = 14.dp),
            )
        }
    }
}
