package example.hq.spike.ui.shell

import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import example.hq.spike.R

/** "Discard what you wrote?": the one question a box with unsent words asks before it goes. */
@Composable
internal fun LeaveTypedDialog(onKeep: () -> Unit, onDiscard: () -> Unit) = ConfirmDialog(
    ConfirmWords(
        title = stringResource(R.string.capture_leave_title), body = stringResource(R.string.capture_leave_body),
        keep = stringResource(R.string.notes_keep_editing), act = stringResource(R.string.capture_leave_act), busy = stringResource(R.string.capture_leave_act), kind = ConfirmKind.Red,
    ),
    onKeep, onDiscard,
)

/**
 * What Back, a tap outside and Cancel do on a dialog somebody types in. With nothing typed it leaves; with [typed] words it asks
 * first, in a window over the dialog; while [busy] it does nothing, so an answer from HQ is never missed.
 */
@Composable
internal fun rememberLeaveTyped(typed: Boolean, busy: Boolean, onLeave: () -> Unit): () -> Unit {
    var asking by remember { mutableStateOf(false) }
    if (asking) {
        Dialog(onDismissRequest = { asking = false }, properties = DialogProperties(usePlatformDefaultWidth = false)) {
            LeaveTypedDialog(onKeep = { asking = false }) { asking = false; onLeave() }
        }
    }
    return { if (!busy) { if (typed) asking = true else onLeave() } }
}
