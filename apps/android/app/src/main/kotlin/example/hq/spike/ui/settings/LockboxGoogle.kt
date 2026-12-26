package example.hq.spike.ui.settings

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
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
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.GooglePlace
import example.hq.spike.data.GoogleSignIn
import example.hq.spike.data.LockboxAccess
import example.hq.spike.data.LockboxWho
import example.hq.spike.ui.firstrun.PlainField
import example.hq.spike.ui.firstrun.SecretField
import example.hq.spike.ui.helpers.OutlineButton
import example.hq.spike.ui.inbox.PrimaryButton
import example.hq.spike.ui.secrets.SecretEntryGuard
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import kotlinx.coroutines.launch

// The shape to copy, the same in every language.
private const val CLIENT_EXAMPLE = "1234-abc.apps.googleusercontent.com"

internal fun openWeb(context: Context, url: String) {
    runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
}

/**
 * Signing in to Google with the owner's own client: asked for once, and kept for the next account. Google opens in the
 * browser, and the Lockbox notices by itself when it is done. [again] is the sign-in to renew, empty for a new one.
 */
@Composable
internal fun ConnectGoogle(s: SheetScope, again: String) {
    val scope = rememberCoroutineScope()
    val hasClient = s.box.items.any { it.isGoogle }
    var clientId by remember { mutableStateOf("") }
    var secret by remember { mutableStateOf("") }
    var shown by remember { mutableStateOf(false) }
    var save by remember { mutableStateOf(true) }
    var otherClient by remember { mutableStateOf(!hasClient) }
    var waiting by remember { mutableStateOf(false) }
    var picks by remember { mutableStateOf<Map<LockboxWho, LockboxAccess>>(emptyMap()) }
    var places by remember { mutableStateOf<List<GooglePlace>>(emptyList()) }
    var from by remember { mutableStateOf<GooglePlace?>(null) }
    // Only the first time: later sign-ins use the client that is in the Lockbox.
    LaunchedEffect(Unit) {
        if (!hasClient) {
            places = s.actions.googleFound()
            from = places.firstOrNull()
        }
    }
    // What the owner has begun to type wins over what HQ found meanwhile.
    val found = from.takeIf { clientId.isBlank() }
    val needsSecret = LockboxFacts.needsClientSecret(clientId)
    val ready = if (found != null) true else if (clientId.isBlank()) hasClient else !needsSecret || secret.isNotBlank()
    val google = stringResource(R.string.lockbox_pick_google)
    val close = { s.onSheet(null) }
    SecretEntryGuard(clientId.isNotEmpty() || secret.isNotEmpty())
    LockboxSheetFrame(stringResource(R.string.lockbox_google), "google-form", s.error, close, mark = { ToolMark(google) }, buttons = {
        if (waiting) OutlineButton(stringResource(R.string.spend_cancel), Modifier.fillMaxWidth(), enabled = !s.busy, onClick = close)
        else PrimaryButton(stringResource(R.string.lockbox_google_go), Modifier.fillMaxWidth().testTag("google-go"), enabled = ready && !s.busy, busy = s.busy) {
            val signIn = GoogleSignIn(again, clientId.trim(), secret.trim(), save, if (again.isEmpty()) LockboxLevels.chosen(s.box.callers, picks, key = false) else emptyList(), found)
            scope.launch {
                if (s.actions.onGoogle(signIn)) {
                    clientId = ""
                    secret = ""
                    waiting = true
                }
            }
        }
    }) {
        if (waiting) {
            Waiting(s, stringResource(R.string.lockbox_google_waiting), stringResource(R.string.lockbox_google_go), "google") { s.actions.onFinishGoogle(it) }
            return@LockboxSheetFrame
        }
        Said(stringResource(R.string.lockbox_google_body))
        if (found != null) Found(places, found, !s.busy) { from = it }
        if (otherClient && found == null) {
            PlainField(stringResource(R.string.lockbox_google_client), clientId, CLIENT_EXAMPLE, !s.busy, fieldModifier = Modifier.testTag("google-client")) { clientId = it }
            Said(stringResource(if (hasClient) R.string.lockbox_google_client_kept else R.string.lockbox_google_client_hint))
        }
        if (needsSecret) {
            val said = stringResource(R.string.lockbox_google_secret)
            SecretField(
                label = said, value = secret, hint = "", show = shown, enabled = !s.busy, fieldModifier = Modifier.testTag("google-secret"),
                showLabel = stringResource(R.string.secret_request_show, said), hideLabel = stringResource(R.string.secret_request_hide, said),
                onShow = { shown = !shown }, onChange = { secret = it },
            )
        }
        Head(stringResource(R.string.lockbox_google_reach))
        Lines(listOf(true to R.string.lockbox_google_save, false to R.string.lockbox_google_read), framed = true) { (value, words) ->
            Radio(stringResource(words), value == save, !s.busy) { save = value }
        }
        if (!otherClient || found != null) OutlineButton(stringResource(R.string.lockbox_google_other_client), Modifier.fillMaxWidth(), enabled = !s.busy) {
            otherClient = true
            from = null
        }
        if (again.isEmpty()) LockboxPick(s.box.callers, google, key = false, picks, !s.busy) { picks = it }
    }
}

/** The owner's own client, seen on their computers. With more than one they pick. */
@Composable
private fun Found(places: List<GooglePlace>, picked: GooglePlace, enabled: Boolean, onPick: (GooglePlace) -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    Column(Modifier.fillMaxWidth().border(2.dp, Mts.BrandGreen, shape).padding(16.dp).testTag("google-found"), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Icon(HqIcons.Check, null, Modifier.size(22.dp), tint = Mts.BrandGreen)
            Text(if (picked.here) stringResource(R.string.lockbox_google_found_here) else stringResource(R.string.lockbox_google_found, picked.computer), style = HqType.BodyBold, color = Mts.Ink)
        }
        Said(stringResource(R.string.lockbox_google_found_body))
        if (places.size > 1) places.forEach { place ->
            Radio(stringResource(R.string.lockbox_google_found_which, place.computer, place.setup), place == picked, enabled) { onPick(place) }
        }
    }
}

/** One of a few ways, in a frame of [Lines]. */
@Composable
internal fun Radio(words: String, on: Boolean, enabled: Boolean, onPick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).selectable(selected = on, enabled = enabled, role = Role.RadioButton, onClick = onPick).padding(horizontal = 16.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(words, style = HqType.BodySm, color = Mts.Ink, modifier = Modifier.weight(1f))
        if (on) Icon(HqIcons.Check, null, Modifier.size(18.dp), tint = Mts.BrandGreen)
    }
}
