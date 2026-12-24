package example.hq.spike.ui.skippermissions

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ui.chat.SheetFrame
import example.hq.spike.ui.helpers.OutlineButton
import example.hq.spike.ui.inbox.PrimaryButton
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import java.util.Date

/** The Chat head's shield, amber while HQ skips permissions. Nothing until HQ has said which it is. */
@Composable
fun SkipPermissionsButton(ui: SkipPermissionsUi, onClick: () -> Unit) {
    val on = ui.status?.active ?: return
    val words = stringResource(if (on) R.string.skip_perm_on_title else R.string.skip_perm_title)
    IconButton(onClick, Modifier.size(48.dp).testTag("skip-permissions-button")) {
        Icon(HqIcons.Shield, words, Modifier.size(24.dp), tint = if (on) Mts.Amber else Mts.Ink)
    }
}

/** Turn it on until turned off, or for a while; while on, turn it off or change the timer. What still waits is the server's list. */
@Composable
fun SkipPermissionsSheet(ui: SkipPermissionsUi, onTurnOn: (SkipPermissionsFor) -> Unit, onTurnOff: () -> Unit, onClose: () -> Unit) {
    val status = ui.status ?: return
    val on = status.active
    val title = stringResource(if (on) R.string.skip_perm_on_title else R.string.skip_perm_title)
    SheetFrame(onClose, top = null) {
        Column(
            Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()).padding(start = 16.dp, end = 16.dp, bottom = 16.dp)
                .semantics { paneTitle = title }.testTag("skip-permissions-sheet"),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Text(title, style = HqType.H2, color = Mts.Ink)
            Text(about(status), style = HqType.BodySm, color = Mts.InkMuted)
            if (on && status.ran > 0) Text(pluralStringResource(R.plurals.skip_perm_ran, status.ran, status.ran.toString()), style = HqType.BodySm, color = Mts.InkMuted)
            PrimaryButton(stringResource(if (on) R.string.skip_perm_turn_off else R.string.skip_perm_turn_on), Modifier.fillMaxWidth().testTag("skip-permissions-switch"), enabled = !ui.busy) {
                if (on) onTurnOff() else onTurnOn(SkipPermissionsFor.UntilOff)
            }
            Text(stringResource(R.string.skip_perm_timer_title), style = HqType.BodySmBold, color = Mts.Ink)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlineButton(stringResource(R.string.walk_away_1h), Modifier.weight(1f).testTag("skip-permissions-1h"), enabled = !ui.busy) { onTurnOn(SkipPermissionsFor.OneHour) }
                OutlineButton(stringResource(R.string.walk_away_3h), Modifier.weight(1f).testTag("skip-permissions-3h"), enabled = !ui.busy) { onTurnOn(SkipPermissionsFor.ThreeHours) }
            }
            OutlineButton(stringResource(R.string.walk_away_until_morning), Modifier.fillMaxWidth().testTag("skip-permissions-morning"), enabled = !ui.busy) { onTurnOn(SkipPermissionsFor.UntilMorning) }
            if (ui.failed) Text(stringResource(R.string.walk_away_failed), style = HqType.BodySm, color = Mts.DangerText)
            if (status.stillWaits.isNotEmpty()) {
                Text(stringResource(R.string.skip_perm_waits_title), style = HqType.BodySmBold, color = Mts.Ink)
                status.stillWaits.forEach { line -> Text("\u2022 $line", style = HqType.BodySm, color = Mts.InkMuted) }
            }
        }
    }
}

@Composable
private fun about(status: SkipPermissionsStatus): String {
    val end = status.endsAtSecs
    return when {
        !status.active -> stringResource(R.string.skip_perm_body)
        end == null -> stringResource(R.string.skip_perm_on_body)
        else -> stringResource(R.string.skip_perm_on_until, android.text.format.DateFormat.getTimeFormat(LocalContext.current).format(Date(end * 1000)))
    }
}
