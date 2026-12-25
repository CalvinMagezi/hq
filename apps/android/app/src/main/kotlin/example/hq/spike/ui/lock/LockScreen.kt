package example.hq.spike.ui.lock

import android.app.Activity
import android.app.KeyguardManager
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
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
import androidx.compose.material3.TextButton
import androidx.compose.foundation.layout.heightIn
import androidx.compose.runtime.LaunchedEffect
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
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqServices
import example.hq.spike.data.ResetKey
import example.hq.spike.data.lockStatus
import example.hq.spike.data.resetChallenge
import example.hq.spike.data.resetPin
import example.hq.spike.data.unlock
import example.hq.spike.ui.settings.PinSteps
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.shell.HideOverlays
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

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

/** Where a reset from this phone stands. */
private sealed interface Reset {
    /** Typing the new PIN twice. */
    data class Typing(val flow: PinSteps.Flow) : Reset
    /** Waiting on the phone's own screen lock before signing [challenge]. */
    data class Confirming(val challenge: String, val pin: String) : Reset
}

/** Signs [challenge] with this phone's reset key and sends the new PIN with it. */
private suspend fun finishReset(client: HqClient, challenge: String, pin: String): ResetEnd = when (val signed = withContext(Dispatchers.Default) { ResetKey.sign(challenge) }) {
    is ResetKey.Signed.Ok -> if (client.resetPin(challenge, signed.signature, pin) == AppLock.Outcome.Open) ResetEnd.Done else ResetEnd.Failed
    ResetKey.Signed.NeedsScreenLock -> ResetEnd.NeedsScreenLock
    ResetKey.Signed.Gone -> ResetEnd.Unavailable
}

private enum class ResetEnd { Done, NeedsScreenLock, Failed, Unavailable }

/**
 * Covers the whole app, opaque, until the PIN is typed. Back does nothing here: the lock is not a sheet to close.
 * A forgotten PIN is reset here when this phone set it and has a screen lock: the owner types a new PIN twice, unlocks
 * the phone, and the phone's reset key signs HQ's challenge (`data/ResetKey.kt`). Otherwise the words under the pad say
 * how it is cleared on the machine HQ runs on.
 */
@Composable
fun LockScreen(onUnlocked: () -> Unit) {
    val context = LocalContext.current
    val client = HqServices.get(context).client
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }
    var last by remember { mutableStateOf<AppLock.Outcome?>(null) }
    var note by remember { mutableStateOf<String?>(null) }
    var canReset by remember { mutableStateOf(false) }
    var reset by remember { mutableStateOf<Reset?>(null) }
    LaunchedEffect(Unit) {
        val status = runCatching { client.lockStatus() }.getOrNull()
        canReset = status?.reset == true && withContext(Dispatchers.Default) { ResetKey.exists() }
    }
    val failed = stringResource(R.string.lock_reset_failed)
    val unavailable = stringResource(R.string.lock_reset_unavailable)
    val differ = stringResource(R.string.lock_pins_differ)
    val short = stringResource(R.string.lock_pin_short)
    val confirmTitle = stringResource(R.string.lock_reset_confirm_title)
    val confirmBody = stringResource(R.string.lock_reset_confirm_body)

    fun ended(end: ResetEnd) {
        busy = false
        when (end) {
            ResetEnd.Done -> { reset = null; onUnlocked() }
            ResetEnd.Failed -> { reset = null; note = failed }
            ResetEnd.Unavailable -> { reset = null; canReset = false; note = unavailable }
            ResetEnd.NeedsScreenLock -> { reset = null; note = failed }
        }
    }

    val confirm = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
        val waiting = reset as? Reset.Confirming
        if (result.resultCode != Activity.RESULT_OK || waiting == null) {
            reset = null
            busy = false
            return@rememberLauncherForActivityResult
        }
        scope.launch { ended(finishReset(client, waiting.challenge, waiting.pin)) }
    }

    /** The new PIN was typed twice: get a challenge, and sign it, asking for the screen lock first when needed. */
    fun send(pin: String) {
        busy = true
        note = null
        scope.launch {
            val challenge = client.resetChallenge() ?: return@launch ended(ResetEnd.Failed)
            when (val end = finishReset(client, challenge, pin)) {
                ResetEnd.NeedsScreenLock -> {
                    @Suppress("DEPRECATION")
                    val intent = context.getSystemService(KeyguardManager::class.java)?.createConfirmDeviceCredentialIntent(confirmTitle, confirmBody)
                    if (intent == null) ended(ResetEnd.Unavailable) else {
                        reset = Reset.Confirming(challenge, pin)
                        confirm.launch(intent)
                    }
                }
                else -> ended(end)
            }
        }
    }

    BackHandler { if (reset != null && !busy) reset = null }
    HideOverlays()
    // Takes every touch, so nothing under the lock can be tapped through it.
    Box(Modifier.fillMaxSize().background(Mts.Surface000).clickable(interactionSource = remember { MutableInteractionSource() }, indication = null) {}, contentAlignment = Alignment.Center) {
        Column(
            Modifier.safeDrawingPadding().verticalScroll(rememberScrollState()).padding(16.dp).widthIn(max = 360.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Icon(HqIcons.Lock, null, Modifier.size(32.dp), tint = Mts.Ink)
            Text(stringResource(R.string.lock_title), style = HqType.H2, color = Mts.Ink)
            val typing = (reset as? Reset.Typing)?.flow
            if (typing != null) {
                val label = if (typing.step == PinSteps.Step.Repeat) stringResource(R.string.lock_repeat_pin) else stringResource(R.string.lock_new_pin)
                PinPad(label, busy) { digits ->
                    when (val next = PinSteps.typed(typing, digits)) {
                        is PinSteps.Next.Ask -> reset = Reset.Typing(next.flow)
                        is PinSteps.Next.Differ -> { reset = Reset.Typing(next.flow); note = differ }
                        is PinSteps.Next.TooShort -> note = short
                        is PinSteps.Next.Send -> send(next.pin)
                    }
                }
                Text(note ?: "", style = HqType.BodySm, color = Mts.Amber, textAlign = TextAlign.Center)
                TextButton({ if (!busy) { reset = null; note = null } }, Modifier.heightIn(min = 48.dp)) {
                    Text(stringResource(R.string.lock_cancel), style = HqType.BodyBold, color = Mts.InkMuted)
                }
            } else {
                PinPad(stringResource(R.string.lock_enter_pin), busy) { pin ->
                    busy = true
                    scope.launch {
                        val outcome = client.unlock(pin)
                        busy = false
                        if (outcome == AppLock.Outcome.Open) onUnlocked() else last = outcome
                    }
                }
                Text(note ?: last?.let { refusal(it) } ?: "", style = HqType.BodySm, color = Mts.Amber, textAlign = TextAlign.Center)
                if (canReset) {
                    TextButton({ if (!busy) { reset = Reset.Typing(PinSteps.start(PinSteps.Mode.Set)); note = null; last = null } }, Modifier.heightIn(min = 48.dp)) {
                        Text(stringResource(R.string.lock_reset_button), style = HqType.BodyBold, color = Mts.BrandBlue, textAlign = TextAlign.Center)
                    }
                } else {
                    Text(stringResource(R.string.lock_forgot), style = HqType.Caption, color = Mts.InkMuted, textAlign = TextAlign.Center)
                }
            }
        }
    }
}
