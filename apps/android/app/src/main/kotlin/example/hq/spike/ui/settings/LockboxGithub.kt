package example.hq.spike.ui.settings

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import example.hq.spike.R
import example.hq.spike.data.LockboxAccess
import example.hq.spike.data.LockboxWho
import example.hq.spike.ui.helpers.OutlineButton
import example.hq.spike.ui.inbox.PrimaryButton
import example.hq.spike.ui.theme.Mts
import kotlinx.coroutines.launch

/**
 * Connecting GitHub. There is nothing to type: GitHub's pages open in the browser and come back to HQ, and the
 * Lockbox notices by itself when it is done. [again] is the sign-in to renew, empty for a new one.
 */
@Composable
internal fun ConnectGitHub(s: SheetScope, again: String) {
    val scope = rememberCoroutineScope()
    var waiting by remember { mutableStateOf(false) }
    var picks by remember { mutableStateOf<Map<LockboxWho, LockboxAccess>>(emptyMap()) }
    val github = stringResource(R.string.lockbox_pick_github)
    val close = { s.onSheet(null) }
    LockboxSheetFrame(github, "github-form", s.error, close, mark = { ToolMark(github) }, buttons = {
        if (waiting) OutlineButton(stringResource(R.string.spend_cancel), Modifier.fillMaxWidth(), enabled = !s.busy, onClick = close)
        else PrimaryButton(stringResource(R.string.lockbox_github_go), Modifier.fillMaxWidth().testTag("github-go"), enabled = !s.busy, busy = s.busy) {
            val agents = if (again.isEmpty()) LockboxLevels.chosen(s.box.callers, picks, key = false) else emptyList()
            scope.launch { if (s.actions.onGitHub(again, agents)) waiting = true }
        }
    }) {
        if (waiting) {
            Said(stringResource(R.string.lockbox_github_waiting), Mts.Ink)
            OutlineButton(stringResource(R.string.lockbox_github_go), Modifier.fillMaxWidth(), enabled = !s.busy, onClick = s.actions.onOpenAgain)
            return@LockboxSheetFrame
        }
        Said(stringResource(R.string.lockbox_github_body))
        if (again.isEmpty()) LockboxPick(s.box.callers, github, key = false, picks, !s.busy) { picks = it }
    }
}
