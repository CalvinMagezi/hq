package example.hq.spike.ui.settings

import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.voice.AssistantRole

/**
 * Why a page needs one of Android's permissions, and the button that asks for it. Once it was [refused] Android may not show its
 * question again, so the button then opens the phone's own page for HQ, where it can be turned on.
 */
@Composable
internal fun AccessAsk(refused: Boolean, @StringRes need: Int, @StringRes denied: Int, @StringRes allow: Int, onAsk: () -> Unit) {
    val c = LocalContext.current
    Notice(stringResource(if (refused) denied else need), HqIcons.Info, warn = refused)
    Column(Modifier.padding(horizontal = 16.dp, vertical = 12.dp)) {
        if (refused) CardButton(stringResource(R.string.notif_open_android_settings), true) { PhoneIntents.startFirst(c, listOf(AssistantRole.appInfo(c))) }
        else CardButton(stringResource(allow), true, onAsk)
    }
}
