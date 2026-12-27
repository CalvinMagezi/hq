package example.hq.spike.ui.settings

import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ui.shell.rememberWords
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/** Rows that open the pages one level down. Home is short, so the pages that left it are drawn here, under the page that holds them. */
@Composable
internal fun LinkRows(rows: List<HomeRow>, onPage: (SettingsPage) -> Unit, onAction: (String) -> Unit) {
    Group {
        rows.forEachIndexed { i, r -> NavRow(r, i == 0) { if (r.page != null) onPage(r.page) else onAction(r.key) } }
    }
}

/** Permissions and privacy: the phone's own pages (notifications, the assistant, calendar, contacts, finance messages, capture), each with the state Android reports. */
@Composable
internal fun PrivacyPage(ui: SettingsUi, actions: SettingsActions) {
    Page {
        // The app lock lives here: Home only says, in one line on this row, when it is off.
        if (actions.live) AppLockCard()
        if (actions.live) ControlCard()
        if (actions.live) PowerCutCard()
        Text(stringResource(R.string.settings_privacy_intro), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(start = 20.dp, top = 8.dp, end = 20.dp, bottom = 8.dp))
        LinkRows(SettingsWords.privacyRows(ui.phone), actions.onPage, actions.onPhoneRow)
    }
}

/** The pages under What HQ may do that are things HQ does by itself: what it remembers, suggests, files under topics and reminds. */
@Composable
internal fun DoesByItselfRows(onPage: (SettingsPage) -> Unit) {
    val w = rememberWords()
    Label(stringResource(R.string.settings_label_does_by_itself))
    LinkRows(SettingsWords.doesByItself(w), onPage) {}
}

/** The chat apps, the computers and GitHub, one tap below Devices and accounts. */
@Composable
internal fun AccountRows(ui: SettingsUi, actions: SettingsActions) {
    val w = rememberWords()
    Label(stringResource(R.string.settings_label_accounts))
    LinkRows(SettingsWords.accountRows(w, ui.snap), actions.onPage, actions.onPhoneRow)
    Text(SettingsWords.claudeViaLaptop(w), style = SmallText, color = Mts.InkMuted, modifier = Modifier.padding(start = 20.dp, top = 8.dp, end = 20.dp))
}
