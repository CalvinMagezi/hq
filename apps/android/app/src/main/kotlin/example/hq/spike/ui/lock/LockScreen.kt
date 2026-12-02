package example.hq.spike.ui.lock

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.AppLock
import example.hq.spike.data.HqServices
import example.hq.spike.data.unlock
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import kotlinx.coroutines.launch

/** The words for a PIN HQ refused. */
@Composable
fun refusal(outcome: AppLock.Outcome): String = when (outcome) {
    AppLock.Outcome.Open -> ""
    AppLock.Outcome.Unreachable -> stringResource(R.string.lock_cant_reach)
    is AppLock.Outcome.Wait -> stringResource(R.string.lock_wait, outcome.waitSecs.toString())
    is AppLock.Outcome.Wrong -> when {
        outcome.waitSecs > 0 -> stringResource(R.string.lock_wait, outcome.waitSecs.toString())
        outcome.triesLeft > 0 -> pluralStringResource(R.plurals.lock_wrong, outcome.triesLeft, outcome.triesLeft.toString())
        else -> stringResource(R.string.lock_wrong_no_tries)
    }
}

/**
 * A number pad drawn by the app, not the system keyboard: big keys, no keyboard to load on a slow phone, and nothing a
 * keyboard app could learn. [onSubmit] gets the typed digits.
 */
@Composable
fun PinPad(label: String, busy: Boolean, onSubmit: (String) -> Unit) {
    var pin by remember { mutableStateOf("") }
    Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(16.dp)) {
        Text(label, style = HqType.Body, color = Mts.Ink)
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp), modifier = Modifier.semantics { contentDescription = "${pin.length}" }) {
            repeat(maxOf(AppLock.MIN_PIN, pin.length)) { i ->
                val on = i < pin.length
                Box(Modifier.size(12.dp).clip(CircleShape).then(if (on) Modifier.background(Mts.Ink) else Modifier.border(2.dp, Mts.InkMuted, CircleShape)))
            }
        }
        val rows = listOf(listOf("1", "2", "3"), listOf("4", "5", "6"), listOf("7", "8", "9"))
        rows.forEach { row ->
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                row.forEach { d -> Key(stringResource(R.string.lock_digit, d), !busy, { if (pin.length < AppLock.MAX_PIN) pin += d }) { Text(d, style = HqType.H2, color = Mts.Ink) } }
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Key(stringResource(R.string.lock_delete_digit), !busy && pin.isNotEmpty(), { pin = pin.dropLast(1) }) { Icon(HqIcons.ArrowBack, null, Modifier.size(24.dp), tint = Mts.Ink) }
            Key(stringResource(R.string.lock_digit, "0"), !busy, { if (pin.length < AppLock.MAX_PIN) pin += "0" }) { Text("0", style = HqType.H2, color = Mts.Ink) }
            Key(label, !busy && pin.length >= AppLock.MIN_PIN, { onSubmit(pin); pin = "" }, go = true) { Icon(HqIcons.Check, null, Modifier.size(24.dp), tint = Mts.OnGreen) }
        }
    }
}

@Composable
private fun Key(description: String, enabled: Boolean, onClick: () -> Unit, go: Boolean = false, content: @Composable () -> Unit) {
    Box(
        Modifier.size(72.dp, 64.dp).clip(CircleShape).background(if (go) Mts.BrandGreen else Mts.Surface200).alpha(if (enabled) 1f else 0.4f)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick).semantics { contentDescription = description },
        contentAlignment = Alignment.Center,
    ) { content() }
}

/**
 * Covers the whole app, opaque, until the PIN is typed. Back does nothing here: the lock is not a sheet to close.
 * The words under the pad say how a forgotten PIN is cleared, since there is no reset from the phone itself.
 */
@Composable
fun LockScreen(onUnlocked: () -> Unit) {
    val client = HqServices.get(LocalContext.current).client
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }
    var last by remember { mutableStateOf<AppLock.Outcome?>(null) }
    BackHandler {}
    // Takes every touch, so nothing under the lock can be tapped through it.
    Box(Modifier.fillMaxSize().background(Mts.Surface000).clickable(interactionSource = remember { MutableInteractionSource() }, indication = null) {}, contentAlignment = Alignment.Center) {
        Column(
            Modifier.safeDrawingPadding().verticalScroll(rememberScrollState()).padding(16.dp).widthIn(max = 360.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Icon(HqIcons.Lock, null, Modifier.size(32.dp), tint = Mts.Ink)
            Text(stringResource(R.string.lock_title), style = HqType.H2, color = Mts.Ink)
            PinPad(stringResource(R.string.lock_enter_pin), busy) { pin ->
                busy = true
                scope.launch {
                    val outcome = client.unlock(pin)
                    busy = false
                    if (outcome == AppLock.Outcome.Open) onUnlocked() else last = outcome
                }
            }
            Text(last?.let { refusal(it) } ?: "", style = HqType.BodySm, color = Mts.Amber, textAlign = TextAlign.Center)
            Text(stringResource(R.string.lock_forgot), style = HqType.Caption, color = Mts.InkMuted, textAlign = TextAlign.Center)
        }
    }
}
