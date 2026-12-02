package example.hq.spike.ui.firstrun

import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import example.hq.spike.bridge.GiftFailure
import example.hq.spike.bridge.GiftState
import example.hq.spike.ui.chat.Spinner
import example.hq.spike.ui.pairing.QrScanner
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/**
 * Receiving model access from someone the person trusts (`hq provision give` on their machine): scan or paste their
 * code, read them six digits, and the key they send is tested and sealed on this phone. No card is needed.
 */
enum class GiftMode { Choose, Scan, Paste, Confirm }

/** The gift screen's own state. What the bridge reports is in [GiftState]; the key is never here. */
data class GiftUi(
    val mode: GiftMode = GiftMode.Choose,
    /** The paste field, or a link from outside the app that waits for the person to confirm it. */
    val link: String = "",
    /** A code was taken and the bridge is starting. */
    val waiting: Boolean = false,
    val state: GiftState = GiftState.Idle,
    val line: String? = null,
)

/** Every string the gift screen shows. Plain and short: the person may be new to all of this. */
object GiftWords {
    const val ENTRY = "Someone is giving me access"
    const val TITLE = "Get access from someone you trust"
    const val BODY = "Someone who pays for an AI service can share it with you. Ask them to show their HQ code on their screen."
    const val SCAN = "Scan their code"
    const val PASTE = "Paste their link"
    const val PASTE_LABEL = "Their link"
    const val PASTE_HINT = "hqpair://ticket/..."
    const val CONTINUE = "Continue"
    const val CONFIRM = "Use this code to get access from someone you trust?"
    const val SCAN_HELP = "Point the camera at the code on their screen."
    const val CAMERA_NEEDED = "The camera is needed to scan. You can paste their link instead."
    const val ASKING_CAMERA = "Asking for the camera..."
    const val NOT_A_CODE = "That is not an HQ code."
    const val CONNECTING = "Connecting to their machine..."
    const val DIGITS_TITLE = "Read these numbers to them"
    const val DIGITS_BODY = "They type them on their machine. Nothing is shared until they do."
    const val SAVING = "Saving the key on this phone..."
    const val DONE_TITLE = "You have access"
    const val PAYS = "Their account pays for what HQ does here. They can see and limit the spending."
    const val TRY_AGAIN = "Try again"
    const val ALREADY_KEYED = "This code shares access to an AI service. HQ on this phone already has a key, so nothing was changed."

    fun checking(from: String) = if (from.isBlank()) "Checking that the key works..." else "Got a key from $from. Checking that it works..."
    fun done(from: String) = if (from.isBlank()) "The key works and is sealed on this phone." else "The key from $from works and is sealed on this phone."
    fun model(model: String) = if (model.isBlank()) "HQ will use the service's usual low-cost model." else "HQ will use $model."

    fun failed(reason: GiftFailure): String = when (reason) {
        GiftFailure.Keyed -> "HQ on this phone already has a key. Nothing was changed."
        GiftFailure.BadLink -> "That code is not for sharing access. Ask them to show it again."
        GiftFailure.Unreachable -> "Could not reach their machine. Be on the same Wi-Fi as them, or ask them to make the code with a relay (--relay default). Then try again with a new code."
        GiftFailure.Refused -> "Their machine said no. Ask them for a new code."
        GiftFailure.Declined -> "They did not type the numbers, or typed different ones. Ask them for a new code."
        GiftFailure.BadKey -> "The key they sent did not work with the AI service. Nothing was saved. Ask them to check it."
        GiftFailure.NotSaved -> "The key could not be sealed on this phone. Nothing was saved."
        GiftFailure.Stopped -> "The connection stopped. Try again."
        GiftFailure.Other -> "Something went wrong. Try again."
    }

    /** "123456" as "123 456": easier to read out. */
    fun spaced(digits: String) = if (digits.length == 6) digits.substring(0, 3) + " " + digits.substring(3) else digits
}

class GiftActions(
    val onMode: (GiftMode) -> Unit,
    val onLink: (String) -> Unit,
    /** Text from the scanner or the paste field. */
    val onCode: (String) -> Unit,
    val onAgain: () -> Unit,
    val onNext: () -> Unit,
    val onBack: () -> Unit,
)

@Composable
fun GiftStep(gift: GiftUi, actions: GiftActions) {
    Heading(GiftWords.TITLE, GiftWords.BODY)
    val state = gift.state
    when {
        state is GiftState.Done -> {
            Text(GiftWords.DONE_TITLE, style = HqType.BodyBold, color = Mts.Ink)
            Message(GiftWords.done(state.from), good = true)
            Text(GiftWords.model(state.model), style = HqType.Body, color = Mts.Ink)
            Text(GiftWords.PAYS, style = HqType.BodySm, color = Mts.InkMuted)
            GreenPill(FirstRunWords.NEXT, onClick = actions.onNext)
        }
        state is GiftState.Failed -> {
            Message(GiftWords.failed(state.reason))
            GreenPill(GiftWords.TRY_AGAIN, onClick = actions.onAgain)
            TextAction(FirstRunWords.BACK, onClick = actions.onBack)
        }
        state is GiftState.ShowDigits -> {
            Text(GiftWords.DIGITS_TITLE, style = HqType.BodyBold, color = Mts.Ink)
            Text(
                GiftWords.spaced(state.value),
                style = HqType.H2.copy(fontSize = 44.sp, letterSpacing = 0.2.em, fontFamily = FontFamily.Monospace),
                color = Mts.Ink, textAlign = TextAlign.Center,
                modifier = Modifier.fillMaxWidth().padding(vertical = 24.dp).testTag("gift-digits"),
            )
            Text(GiftWords.DIGITS_BODY, style = HqType.BodySm, color = Mts.InkMuted)
            TextAction(FirstRunWords.BACK, onClick = actions.onBack)
        }
        gift.waiting || state.inFlight -> {
            val line = when (state) {
                is GiftState.Checking -> GiftWords.checking(state.from)
                is GiftState.Saving -> GiftWords.SAVING
                else -> GiftWords.CONNECTING
            }
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                Spinner(20)
                Text(line, style = HqType.Body, color = Mts.Ink)
            }
            // Leaving while the key is being sealed would leave the person unsure whether it was.
            if (state !is GiftState.Checking && state !is GiftState.Saving) TextAction(FirstRunWords.BACK, onClick = actions.onBack)
        }
        else -> Taking(gift, actions)
    }
}

/** Where the code comes from: the camera, a paste, or a link opened from outside that the person confirms. */
@Composable
private fun Taking(gift: GiftUi, actions: GiftActions) {
    when (gift.mode) {
        GiftMode.Choose -> {
            gift.line?.let { Message(it) }
            GreenPill(GiftWords.SCAN) { actions.onMode(GiftMode.Scan) }
            OutlinePill(GiftWords.PASTE) { actions.onMode(GiftMode.Paste) }
        }
        GiftMode.Scan -> GiftScanner(gift, actions)
        GiftMode.Paste -> {
            PlainField(GiftWords.PASTE_LABEL, gift.link, GiftWords.PASTE_HINT, onChange = actions.onLink)
            gift.line?.let { Message(it) }
            GreenPill(GiftWords.CONTINUE, enabled = gift.link.isNotBlank()) { actions.onCode(gift.link) }
        }
        GiftMode.Confirm -> {
            Text(GiftWords.CONFIRM, style = HqType.Body, color = Mts.Ink)
            GreenPill(GiftWords.CONTINUE) { actions.onCode(gift.link) }
        }
    }
    TextAction(FirstRunWords.BACK, onClick = actions.onBack)
}

@Composable
private fun GiftScanner(gift: GiftUi, actions: GiftActions) {
    val context = LocalContext.current
    var granted by remember { mutableStateOf(ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) }
    var asked by remember { mutableStateOf(false) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted = it; asked = true }
    LaunchedEffect(Unit) { if (!granted) ask.launch(Manifest.permission.CAMERA) }
    if (granted) {
        Text(GiftWords.SCAN_HELP, style = HqType.Body, color = Mts.InkMuted)
        gift.line?.let { Message(it) }
        Box(Modifier.fillMaxWidth().height(320.dp).clip(RoundedCornerShape(12.dp))) {
            QrScanner(Modifier.fillMaxWidth().height(320.dp).testTag("gift-scanner")) { actions.onCode(it) }
        }
    } else {
        Text(if (asked) GiftWords.CAMERA_NEEDED else GiftWords.ASKING_CAMERA, style = HqType.Body, color = Mts.InkMuted)
    }
    OutlinePill(GiftWords.PASTE) { actions.onMode(GiftMode.Paste) }
}
