package example.hq.spike.ui.settings

import android.Manifest
import android.content.SharedPreferences
import androidx.annotation.StringRes
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import example.hq.spike.R
import example.hq.spike.data.HqServices
import example.hq.spike.finance.AndroidSmsReader
import example.hq.spike.finance.FinanceLastImport
import example.hq.spike.finance.FinancePrefs
import example.hq.spike.finance.FinanceProblem
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle

/** "Finance": opt-in switch, READ_SMS permission ask (only shown here), and last import counts. */
@Composable
internal fun FinancePage(onReview: () -> Unit) {
    val c = LocalContext.current.applicationContext
    val prefs = remember { FinancePrefs(c) }
    val services = remember { HqServices.get(c) }
    val autoProblem by services.autoImportProblem.collectAsStateWithLifecycle()
    var enabled by remember { mutableStateOf(prefs.isEnabled()) }
    var autoImport by remember { mutableStateOf(prefs.isAutoImportEnabled()) }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    var allowed by remember { mutableStateOf(AndroidSmsReader.hasPermission(c)) }
    var asked by remember { mutableStateOf(false) }
    var summary by remember { mutableStateOf(prefs.lastSummary()) }
    DisposableEffect(prefs, lifecycle) {
        val listener = SharedPreferences.OnSharedPreferenceChangeListener { _, _ ->
            enabled = prefs.isEnabled()
            autoImport = prefs.isAutoImportEnabled()
            summary = prefs.lastSummary()
        }
        val resume = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_RESUME) {
                allowed = AndroidSmsReader.hasPermission(c)
                services.financeObserver.refresh()
            }
        }
        prefs.observe(listener)
        lifecycle.addObserver(resume)
        onDispose {
            prefs.stopObserving(listener)
            lifecycle.removeObserver(resume)
        }
    }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        allowed = AndroidSmsReader.hasPermission(c)
        asked = true
        services.financeObserver.refresh()
    }
    Page {
        Text(
            stringResource(R.string.finance_intro),
            style = HqType.BodySm,
            color = Mts.InkMuted,
            modifier = Modifier.padding(start = 20.dp, top = 8.dp, end = 20.dp),
        )
        Group {
            FinanceToggleRow(R.string.finance_switch_title, R.string.finance_switch_note, enabled) { on ->
                prefs.setEnabled(on)
            }
            Divider()
            FinanceToggleRow(
                R.string.finance_auto_title, R.string.finance_auto_note,
                checked = autoImport, available = autoImport || (enabled && allowed),
            ) { on ->
                prefs.setAutoImportEnabled(on)
            }
        }
        if (allowed) {
            Notice(stringResource(R.string.finance_allowed_note), HqIcons.Check)
        } else {
            Notice(stringResource(if (asked) R.string.finance_denied_note else R.string.finance_need_access), HqIcons.Info, warn = asked)
            Column(Modifier.padding(horizontal = 16.dp, vertical = 12.dp)) {
                CardButton(stringResource(R.string.finance_allow), true) { ask.launch(Manifest.permission.READ_SMS) }
            }
        }
        if (enabled && allowed && autoImport) autoProblem?.let {
            Notice(stringResource(it.messageRes), HqIcons.Info, warn = true)
            Column(Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) {
                CardButton(stringResource(R.string.notice_action_try_again), false) {
                    services.financeObserver.refresh(catchUp = true)
                }
            }
        }
        Label(stringResource(R.string.finance_last_import_label))
        Group { FinanceSummaryBody(summary) }
        Text(
            stringResource(R.string.finance_drafts_note),
            style = HqType.BodySm,
            color = Mts.InkMuted,
            modifier = Modifier.padding(start = 20.dp, top = 8.dp, end = 20.dp),
        )
        Column(Modifier.padding(horizontal = 16.dp, vertical = 12.dp)) {
            CardButton(stringResource(R.string.finance_review_title), false, onReview)
        }
    }
}

@Composable
private fun FinanceToggleRow(
    @StringRes title: Int,
    @StringRes note: Int,
    checked: Boolean,
    available: Boolean = true,
    onToggle: (Boolean) -> Unit,
) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 64.dp).padding(horizontal = 16.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(16.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(stringResource(title), style = HqType.BodyBold, color = Mts.Ink)
            Text(stringResource(note), style = HqType.BodySm, color = Mts.InkMuted)
        }
        Switch(
            checked = checked,
            enabled = available,
            onCheckedChange = onToggle,
            colors = SwitchDefaults.colors(
                checkedTrackColor = Mts.BrandGreen,
                checkedThumbColor = Mts.OnGreen,
                checkedBorderColor = Mts.BrandGreen,
                uncheckedTrackColor = Mts.Surface200,
                uncheckedThumbColor = Mts.Line,
                uncheckedBorderColor = Mts.Line,
            ),
        )
    }
}

@Composable
private fun FinanceSummaryBody(summary: FinanceLastImport?) {
    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        if (summary == null) {
            Text(stringResource(R.string.finance_no_import_yet), style = HqType.BodySm, color = Mts.InkMuted)
            return
        }
        val whenText = remember(summary.importedAtMs) {
            DateTimeFormatter.ofLocalizedDateTime(FormatStyle.MEDIUM, FormatStyle.SHORT)
                .withZone(ZoneId.systemDefault())
                .format(Instant.ofEpochMilli(summary.importedAtMs))
        }
        val counts = summary.counts
        Text(stringResource(R.string.finance_last_import_time, whenText), style = HqType.BodyBold, color = Mts.Ink)
        Text(
            stringResource(R.string.finance_counts_summary, counts.seen, counts.ignored, counts.transactions, counts.added, counts.waitingForReview),
            style = HqType.BodySm,
            color = Mts.InkMuted,
        )
    }
}

@get:StringRes
internal val FinanceProblem.messageRes: Int
    get() = when (this) {
        FinanceProblem.UnreadableLedger -> R.string.finance_review_unreadable
        FinanceProblem.SignIn -> R.string.finance_review_sign_in
        FinanceProblem.Offline -> R.string.finance_review_offline
        FinanceProblem.RequestFailed -> R.string.finance_review_failed
    }
