package example.hq.spike.ui.settings

import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ui.helpers.OutlineButton
import example.hq.spike.ui.inbox.PrimaryButton
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import example.hq.spike.watches.WatchRow
import example.hq.spike.watches.Watches
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private const val POLL_MS = 20_000L
/** Long enough for the watch thread to act on a tap before the list is read again. */
private const val ACT_MS = 800L

/**
 * Watches: what HQ is waiting to happen, and for the ones only this phone can see, the tap that turns them on and the access
 * they need. Open ones first, then what ended this week.
 */
@Composable
internal fun WatchesPage() {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var rows by remember { mutableStateOf<List<WatchRow>?>(null) }
    var offline by remember { mutableStateOf(false) }
    var reload by remember { mutableStateOf(0) }
    var smsAllowed by remember { mutableStateOf(context.checkSelfPermission(Manifest.permission.READ_SMS) == PackageManager.PERMISSION_GRANTED) }
    var notificationsAllowed by remember { mutableStateOf(NotifListenerFacts.granted(context)) }
    val askSms = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        smsAllowed = it
        Watches.poke()
    }
    example.hq.spike.ui.shell.LaunchedWhileStarted(reload) {
        smsAllowed = context.checkSelfPermission(Manifest.permission.READ_SMS) == PackageManager.PERMISSION_GRANTED
        notificationsAllowed = NotifListenerFacts.granted(context)
        Watches.start(context)
        Watches.poke()
        while (true) {
            val got = withContext(Dispatchers.IO) { Watches.all(context) }
            offline = got == null
            if (got != null) rows = got
            delay(POLL_MS)
        }
    }
    fun act(job: () -> Unit) {
        scope.launch {
            withContext(Dispatchers.IO) { job() }
            delay(ACT_MS)
            reload++
        }
    }
    Page {
        val list = rows
        if (offline) Text(stringResource(R.string.watches_offline), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(16.dp))
        if (list == null) {
            if (!offline) Text(stringResource(R.string.watches_loading), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(16.dp))
            return@Page
        }
        if (list.isEmpty()) {
            Text(stringResource(R.string.watches_empty), style = HqType.Body, color = Mts.InkMuted, modifier = Modifier.padding(16.dp))
            return@Page
        }
        val open = list.filter { it.open }
        if (!smsAllowed && open.any { it.readsSms }) {
            Access(stringResource(R.string.watches_allow_sms), stringResource(R.string.watches_allow_sms_button)) { askSms.launch(Manifest.permission.READ_SMS) }
        }
        if (!notificationsAllowed && open.any { it.readsMessages && !it.readsSms }) {
            Access(stringResource(R.string.watches_allow_notifications), stringResource(R.string.watches_allow_notifications_button)) { NotifListenerFacts.openAccess(context) }
        }
        Group {
            list.sortedByDescending { it.open }.forEachIndexed { i, w ->
                if (i > 0) Divider()
                val needsTap = w.open && w.readsMessages && !Watches.isOn(context, w.key)
                Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text(w.title, style = HqType.BodyBold, color = if (w.open) Mts.Ink else Mts.InkMuted)
                    if (w.open) Text(stringResource(R.string.watches_waiting_until, w.waitingFor), style = HqType.BodySm, color = Mts.InkMuted)
                    if (w.fired > 0) Text(pluralStringResource(R.plurals.watches_fired_count, w.fired, w.fired.toString()), style = HqType.BodySm, color = Mts.InkMuted)
                    if (w.onPhone && w.readsMessages && w.open) Text(stringResource(R.string.watches_on_phone_note), style = HqType.BodySm, color = Mts.InkMuted)
                    w.trouble?.takeIf { w.open }?.let { Text(it, style = HqType.BodySm, color = Mts.Amber) }
                    if (needsTap) Text(stringResource(R.string.watches_needs_tap), style = HqType.BodySm, color = Mts.Amber)
                    if (w.open) {
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            if (needsTap) {
                                PrimaryButton(stringResource(R.string.watches_turn_on)) {
                                    act {
                                        // Before the phone has read this rule there is nothing to turn on; the next read brings it.
                                        Watches.ruleOf(context, w.key)?.let { Watches.turnOn(context, w.key, it) } ?: Watches.poke()
                                    }
                                }
                            }
                            val stop = stringResource(R.string.watches_stop_aria, w.title)
                            OutlineButton(stringResource(R.string.watches_stop), Modifier.semantics { contentDescription = stop }) { act { Watches.end(context, w.key) } }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun Access(why: String, button: String, onAllow: () -> Unit) {
    Notice(why)
    Column(Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) { OutlineButton(button, onClick = onAllow) }
}
