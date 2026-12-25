package example.hq.spike.ui.secrets

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.PendingSecret
import example.hq.spike.data.SecretResolution
import example.hq.spike.ui.firstrun.SecretField
import example.hq.spike.ui.helpers.OutlineButton
import example.hq.spike.ui.inbox.PrimaryButton
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import kotlinx.coroutines.launch

/**
 * The card that takes the values an agent asked for. One masked line per variable, shown only while its eye is on; the values go
 * to HQ once and are dropped here. While a line is being typed in or holds a value the window is kept out of screenshots and out of autofill; a card with nothing typed leaves screenshots alone.
 */
@Composable
fun SecretRequestCard(
    request: PendingSecret,
    onFulfill: suspend (String, Map<String, String>) -> SecretResolution,
    onCancel: suspend (String) -> SecretResolution,
    onResolved: (SecretResolution) -> Unit,
    modifier: Modifier = Modifier,
) {
    // Plain remember, never rememberSaveable: a saved value would sit in the instance-state bundle.
    val deliverFailed = stringResource(R.string.secret_request_deliver_failed)
    val cancelFailed = stringResource(R.string.secret_request_cancel_failed)
    val model = remember(request.requestId) { SecretCardModel(request, deliverFailed, cancelFailed) }
    val scope = rememberCoroutineScope()
    SecretEntryGuard(model.needsSecureWindow)
    val shape = RoundedCornerShape(16.dp)
    Column(
        modifier.fillMaxWidth().testTag("secret-card").background(Mts.Surface100, shape).border(1.dp, Mts.Hairline, shape).padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Text(stringResource(R.string.secret_request_title), style = HqType.BodyBold, color = Mts.Ink)
        Text(
            if (request.targetKind == SecretWords.LOCKBOX) request.envFile
            else stringResource(R.string.secret_request_target, request.host, "${request.cwd}/${request.envFile}"),
            style = HqType.BodySm.copy(fontFamily = FontFamily.Monospace), color = Mts.InkMuted, modifier = Modifier.testTag("secret-target"),
        )
        for (account in request.accounts) {
            Text(account, style = HqType.BodySm.copy(fontFamily = FontFamily.Monospace), color = Mts.InkMuted, modifier = Modifier.testTag("secret-account"))
        }
        if (request.reason.isNotBlank()) Text(request.reason, style = HqType.BodySm, color = Mts.Ink)
        for (v in request.vars) {
            val optional = if (v.optional) " (${stringResource(R.string.secret_request_optional)})" else ""
            SecretField(
                label = v.name + (v.label?.let { " ($it)" } ?: "") + optional,
                value = model.values[v.name].orEmpty(),
                hint = stringResource(if (v.optional) R.string.secret_request_placeholder_optional else R.string.secret_request_placeholder),
                show = v.name in model.revealed,
                enabled = !model.busy,
                fieldModifier = Modifier.testTag("secret-input-${v.name}").onFocusChanged { model.focus(v.name, it.isFocused) },
                showLabel = stringResource(R.string.secret_request_show, v.name),
                hideLabel = stringResource(R.string.secret_request_hide, v.name),
                onShow = { model.toggle(v.name) },
                onChange = { model.type(v.name, it) },
            )
        }
        model.error?.let { Text(it, style = HqType.BodySm, color = Mts.DangerText, modifier = Modifier.testTag("secret-error")) }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlineButton(stringResource(R.string.secret_request_cancel), Modifier.testTag("secret-cancel"), enabled = !model.busy) {
                scope.launch { model.cancel(onCancel)?.let(onResolved) }
            }
            PrimaryButton(
                stringResource(if (model.busy) R.string.secret_request_delivering else R.string.secret_request_deliver),
                Modifier.testTag("secret-deliver"), enabled = model.canSubmit, busy = model.busy,
            ) { scope.launch { model.submit(onFulfill)?.let(onResolved) } }
        }
    }
}

/** What stays where a card was: a line of names and a target, never a value. */
@Composable
fun SecretReceiptCard(receipt: SecretResolution, modifier: Modifier = Modifier) {
    val shape = RoundedCornerShape(16.dp)
    val label = stringResource(R.string.secret_receipt_label)
    Text(
        SecretWords.receipt(receipt), style = HqType.BodySm, color = Mts.InkMuted,
        modifier = modifier.fillMaxWidth().testTag("secret-receipt").background(Mts.Surface100, shape).border(1.dp, Mts.Hairline, shape).padding(16.dp).semantics { paneTitle = label },
    )
}

/** Holds the window secure while [active] (a line is being typed in or holds a value), and lets go when it is not, or the card is dismissed or answered. */
@Composable
internal fun SecretEntryGuard(active: Boolean) {
    val window = activityOf(LocalContext.current)?.window ?: return
    DisposableEffect(window, active) {
        if (active) SecretEntryWindow.hold(window)
        onDispose { if (active) SecretEntryWindow.release(window) }
    }
}

private fun activityOf(context: Context): Activity? = generateSequence(context) { (it as? ContextWrapper)?.baseContext }.filterIsInstance<Activity>().firstOrNull()
