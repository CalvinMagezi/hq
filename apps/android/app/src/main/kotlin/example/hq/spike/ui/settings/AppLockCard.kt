package example.hq.spike.ui.settings

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import example.hq.spike.R
import example.hq.spike.data.AppLock
import example.hq.spike.data.HqServices
import example.hq.spike.data.lockStatus
import example.hq.spike.data.removePin
import example.hq.spike.data.ResetKey
import example.hq.spike.data.savePin
import example.hq.spike.ui.lock.PinPad
import example.hq.spike.ui.lock.refusal
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** The steps of setting, changing or turning off the PIN, one number pad at a time. Pure, so it is tested without a phone. */
object PinSteps {
    enum class Mode { Set, Change, Remove }
    enum class Step { Current, New, Repeat }

    data class Flow(val mode: Mode, val step: Step, val current: String = "", val pin: String = "")

    sealed interface Next {
        data class Ask(val flow: Flow) : Next
        /** The second PIN was not the first: start the new PIN again. */
        data class Differ(val flow: Flow) : Next
        data class TooShort(val flow: Flow) : Next
        data class Send(val mode: Mode, val current: String, val pin: String) : Next
    }

    fun start(mode: Mode) = Flow(mode, if (mode == Mode.Set) Step.New else Step.Current)

    fun typed(f: Flow, digits: String): Next = when (f.step) {
        Step.Current -> if (f.mode == Mode.Remove) Next.Send(f.mode, digits, "") else Next.Ask(f.copy(step = Step.New, current = digits))
        Step.New -> if (AppLock.validPin(digits)) Next.Ask(f.copy(step = Step.Repeat, pin = digits)) else Next.TooShort(f)
        Step.Repeat -> if (digits == f.pin) Next.Send(f.mode, f.current, f.pin) else Next.Differ(f.copy(step = Step.New, pin = ""))
    }
}

/**
 * The reset key to send with a saved PIN: a new one when the PIN is first set, or when this phone has none yet. A change
 * keeps the key HQ already holds, so a refused change (wrong current PIN) never leaves the phone with a key HQ does not know.
 */
private fun resetKeyFor(context: android.content.Context, mode: PinSteps.Mode): String? =
    if (mode == PinSteps.Mode.Set || !ResetKey.exists()) ResetKey.make(context) else null

/** Settings, Safety: the app lock. Off says what that leaves open; on says when HQ asks. */
@Composable
internal fun AppLockCard() {
    val context = LocalContext.current
    // Screenshots and word checks draw Settings with no HQ behind it: the card needs a live one, so it stays out there.
    val client = remember { runCatching { HqServices.get(context).client }.getOrNull() } ?: return
    val scope = rememberCoroutineScope()
    var version by remember { mutableIntStateOf(0) }
    var status by remember { mutableStateOf<AppLock.Status?>(null) }
    LaunchedEffect(version) { status = runCatching { client.lockStatus() }.getOrNull() }
    var flow by remember { mutableStateOf<PinSteps.Flow?>(null) }
    var line by remember { mutableStateOf<String?>(null) }
    var refused by remember { mutableStateOf<AppLock.Outcome?>(null) }
    var busy by remember { mutableStateOf(false) }
    val s = status ?: return

    Label(stringResource(R.string.lock_section))
    Group {
        Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(if (s.set) stringResource(R.string.lock_section_on, s.awayMinutes.toString()) else stringResource(R.string.lock_section_off), style = HqType.BodySm, color = Mts.InkMuted)
            line?.let { Text(it, style = HqType.BodySm, color = Mts.Ink) }
            // With no screen lock there is nothing to guard a reset key, so a forgotten PIN cannot be reset here.
            if (!ResetKey.phoneIsSecure(context)) Text(stringResource(R.string.lock_no_screen_lock), style = HqType.BodySm, color = Mts.Amber)
            if (s.set) {
                TextButton({ flow = PinSteps.start(PinSteps.Mode.Change); line = null }, Modifier.heightIn(min = 48.dp)) { Text(stringResource(R.string.lock_change), style = HqType.BodyBold, color = Mts.BrandBlue) }
                TextButton({ flow = PinSteps.start(PinSteps.Mode.Remove); line = null }, Modifier.heightIn(min = 48.dp)) { Text(stringResource(R.string.lock_remove), style = HqType.BodyBold, color = Mts.BrandBlue) }
            } else {
                GreenButton(stringResource(R.string.lock_set)) { flow = PinSteps.start(PinSteps.Mode.Set); line = null }
            }
        }
    }

    val f = flow ?: return
    val saved = stringResource(R.string.lock_saved)
    val removed = stringResource(R.string.lock_removed)
    val differ = stringResource(R.string.lock_pins_differ)
    val short = stringResource(R.string.lock_pin_short)
    var hint by remember(f.mode) { mutableStateOf<String?>(null) }
    Dialog(onDismissRequest = { if (!busy) { flow = null; refused = null } }) {
        Column(
            Modifier.clip(RoundedCornerShape(28.dp)).background(Mts.Surface100).padding(24.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            val label = when (f.step) {
                PinSteps.Step.Current -> stringResource(R.string.lock_current_pin)
                PinSteps.Step.New -> stringResource(R.string.lock_new_pin)
                PinSteps.Step.Repeat -> stringResource(R.string.lock_repeat_pin)
            }
            PinPad(label, busy) { digits ->
                hint = null
                refused = null
                when (val next = PinSteps.typed(f, digits)) {
                    is PinSteps.Next.Ask -> flow = next.flow
                    is PinSteps.Next.Differ -> { flow = next.flow; hint = differ }
                    is PinSteps.Next.TooShort -> hint = short
                    is PinSteps.Next.Send -> {
                        busy = true
                        scope.launch {
                            val outcome = if (next.mode == PinSteps.Mode.Remove) client.removePin(next.current) else client.savePin(next.pin, next.current, withContext(Dispatchers.Default) { resetKeyFor(context, next.mode) })
                            busy = false
                            if (outcome == AppLock.Outcome.Open) {
                                AppLock.rememberSet(context, next.mode != PinSteps.Mode.Remove)
                                line = if (next.mode == PinSteps.Mode.Remove) removed else saved
                                flow = null
                                version++
                            } else {
                                refused = outcome
                                flow = PinSteps.start(next.mode)
                            }
                        }
                    }
                }
            }
            val words = refused?.let { refusal(it) } ?: hint
            Text(words ?: "", style = HqType.BodySm, color = Mts.Amber, textAlign = TextAlign.Center)
            TextButton({ if (!busy) { flow = null; refused = null } }, Modifier.heightIn(min = 48.dp)) { Text(stringResource(R.string.lock_cancel), style = HqType.BodyBold, color = Mts.InkMuted) }
        }
    }
}
