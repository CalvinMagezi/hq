package example.hq.spike.ui.firstrun

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import example.hq.spike.bridge.FollowState
import example.hq.spike.bridge.JoinState
import example.hq.spike.ui.chat.Spinner
import example.hq.spike.ui.pairing.PairLink
import example.hq.spike.ui.pairing.PairingWords
import example.hq.spike.ui.pairing.QrScanner
import example.hq.spike.ui.pairing.ScanCue
import example.hq.spike.ui.pairing.openCameraSettings
import example.hq.spike.ui.pairing.rememberScanState
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import example.hq.spike.ui.theme.codeSize

/**
 * Adding this phone to an HQ that lives on another phone of the same person: scan or paste the code that phone's
 * Add a phone shows, read it six digits, and this phone opens that HQ. It makes no HQ of its own here, so it asks for
 * no AI key. The pairing itself is the one under Pair a device (`BridgeSupervisor.join`); only the way in differs.
 */
enum class JoinMode { Choose, Scan, Paste }

/** The join screen's own state. What the bridge reports comes in as [join] and [follow]; neither holds a key. */
data class JoinUi(
    val mode: JoinMode = JoinMode.Choose,
    val link: String = "",
    /** A code was taken and the bridge is starting. */
    val waiting: Boolean = false,
    val line: String? = null,
    val join: JoinState = JoinState.Idle,
    val follow: FollowState = FollowState.Idle,
    val relay: String? = null,
    /** The app was closed after this phone paired and before its HQ opened: the follow target is already set, so the join is done. */
    val resumed: Boolean = false,
)

/** What the code in hand is, for this screen. A code that only pairs would leave this phone paired and showing nothing. */
enum class JoinCode { Adds, NotOurs, Gift, PairsOnly }

object JoinLogic {
    fun code(text: String?): Pair<JoinCode, String?> {
        val link = PairLink.accept(text) ?: return JoinCode.NotOurs to null
        return when {
            PairLink.isGift(link) -> JoinCode.Gift to null
            !PairLink.addsPhone(link) -> JoinCode.PairsOnly to null
            else -> JoinCode.Adds to link
        }
    }

    /** Where the screen is, from the bridge's two reports. One place decides, so the words and the buttons cannot disagree. */
    fun phase(ui: JoinUi): JoinPhase {
        val j = ui.join
        return when {
            j is JoinState.Failed -> JoinPhase.Failed(j.why)
            j is JoinState.ShowDigits -> JoinPhase.Digits(j.value)
            j is JoinState.Done && !j.show -> JoinPhase.Failed(JoinWords.NOT_ADD_CODE)
            j is JoinState.Done || ui.resumed -> when (val f = ui.follow) {
                is FollowState.Showing -> JoinPhase.Ready
                is FollowState.Failed -> JoinPhase.OpenFailed(f.why)
                else -> JoinPhase.Opening
            }
            j == JoinState.Connecting || ui.waiting -> JoinPhase.Connecting
            else -> JoinPhase.Taking
        }
    }
}

sealed interface JoinPhase {
    data object Taking : JoinPhase
    data object Connecting : JoinPhase
    data class Digits(val value: String) : JoinPhase
    /** Paired and let in; waiting for the other phone to restart HQ and answer. */
    data object Opening : JoinPhase
    /** The other phone's HQ is answering: the person can open it. */
    data object Ready : JoinPhase
    data class OpenFailed(val why: String) : JoinPhase
    data class Failed(val why: String) : JoinPhase
}

object JoinWords {
    const val ENTRY = "Add this phone to my HQ"
    const val ENTRY_NOTE = "For a phone you add to an HQ you already have. It shows that HQ, so there is no AI key to find and no second set of notes."
    const val TITLE = "Add this phone to your HQ"
    const val BODY = "On the phone that holds your HQ, open Pair a device and press Add a phone. It shows a code."
    const val SCAN = "Scan the code"
    const val PASTE = "Paste the link"
    const val PASTE_LABEL = "The link"
    const val PASTE_HINT = "hqpair://ticket/..."
    const val CONTINUE = "Continue"
    const val SCAN_HELP = "Point the camera at the code on your other phone."
    const val ASKING_CAMERA = "Asking for the camera..."
    const val CONNECTING = "Connecting to your other phone..."
    const val DIGITS_TITLE = "Type these numbers on your other phone"
    const val DIGITS_BODY = "This phone is added only if they match. Then it opens your HQ."
    const val OPENING_TITLE = "Opening your HQ"
    const val READY_TITLE = "This phone is added"
    const val READY_BODY = "It shows the HQ that lives on your other phone. Your notes and chat stay there."
    const val OPEN = "Open my HQ"
    const val TRY_AGAIN = "Try again"
    const val NOT_ADD_CODE = "That code pairs a device but does not add a phone. On your other phone, press Add a phone and use that code."
    const val GIFT_CODE = "That code shares access to an AI service. On your other phone, press Add a phone and use that code instead."
    const val NOT_OURS = "That is not an HQ code. On your other phone, open Pair a device and press Add a phone."
    const val STOPPED = "The bridge did not start. Try again."

    fun failed(why: String, relay: String?) = PairingWords.joinFailed(why, relay)
    fun openFailed(why: String) = "This phone is paired, but your HQ did not open: $why You can try again."
    fun spaced(digits: String) = if (digits.length == 6) digits.substring(0, 3) + " " + digits.substring(3) else digits

    fun refusal(code: JoinCode): String? = when (code) {
        JoinCode.Adds -> null
        JoinCode.NotOurs -> NOT_OURS
        JoinCode.Gift -> GIFT_CODE
        JoinCode.PairsOnly -> NOT_ADD_CODE
    }
}

class JoinActions(
    val onMode: (JoinMode) -> Unit,
    val onLink: (String) -> Unit,
    /** Text from the scanner or the paste field. */
    val onCode: (String) -> Unit,
    val onAgain: () -> Unit,
    val onRetryOpen: () -> Unit,
    val onOpen: () -> Unit,
    val onBack: () -> Unit,
)

@Composable
fun JoinStep(join: JoinUi, actions: JoinActions) {
    Heading(JoinWords.TITLE, JoinWords.BODY)
    when (val phase = JoinLogic.phase(join)) {
        JoinPhase.Taking -> Taking(join, actions)
        JoinPhase.Connecting -> {
            Working(JoinWords.CONNECTING)
            TextAction(FirstRunWords.BACK, onClick = actions.onBack)
        }
        is JoinPhase.Digits -> {
            Text(JoinWords.DIGITS_TITLE, style = HqType.BodyBold, color = Mts.Ink)
            Text(
                JoinWords.spaced(phase.value),
                style = HqType.H2.copy(fontSize = codeSize(44), letterSpacing = 0.2.em, fontFamily = FontFamily.Monospace),
                color = Mts.Ink, textAlign = TextAlign.Center,
                modifier = Modifier.fillMaxWidth().padding(vertical = 24.dp).testTag("join-digits"),
            )
            Text(JoinWords.DIGITS_BODY, style = HqType.BodySm, color = Mts.InkMuted)
            TextAction(FirstRunWords.BACK, onClick = actions.onBack)
        }
        JoinPhase.Opening -> {
            Text(JoinWords.OPENING_TITLE, style = HqType.BodyBold, color = Mts.Ink)
            Working(PairingWords.OPENING_ITS_HQ)
        }
        JoinPhase.Ready -> {
            Text(JoinWords.READY_TITLE, style = HqType.BodyBold, color = Mts.Ink)
            Message(JoinWords.READY_BODY, good = true)
            GreenPill(JoinWords.OPEN, onClick = actions.onOpen)
        }
        is JoinPhase.OpenFailed -> {
            Message(JoinWords.openFailed(phase.why))
            GreenPill(JoinWords.TRY_AGAIN, onClick = actions.onRetryOpen)
            TextAction(FirstRunWords.BACK, onClick = actions.onBack)
        }
        is JoinPhase.Failed -> {
            Message(JoinWords.failed(phase.why, join.relay))
            GreenPill(JoinWords.TRY_AGAIN, onClick = actions.onAgain)
            TextAction(FirstRunWords.BACK, onClick = actions.onBack)
        }
    }
}

@Composable
private fun Working(line: String) {
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
        Spinner(20)
        Text(line, style = HqType.Body, color = Mts.Ink)
    }
}

/** Where the code comes from: the camera or a paste. */
@Composable
private fun Taking(join: JoinUi, actions: JoinActions) {
    when (join.mode) {
        JoinMode.Choose -> {
            join.line?.let { Message(it) }
            GreenPill(JoinWords.SCAN) { actions.onMode(JoinMode.Scan) }
            OutlinePill(JoinWords.PASTE) { actions.onMode(JoinMode.Paste) }
        }
        JoinMode.Scan -> JoinScanner(join, actions)
        JoinMode.Paste -> {
            PlainField(JoinWords.PASTE_LABEL, join.link, JoinWords.PASTE_HINT, onChange = actions.onLink)
            join.line?.let { Message(it) }
            GreenPill(JoinWords.CONTINUE, enabled = join.link.isNotBlank()) { actions.onCode(join.link) }
        }
    }
    TextAction(FirstRunWords.BACK, onClick = actions.onBack)
}

@Composable
private fun JoinScanner(join: JoinUi, actions: JoinActions) {
    val context = LocalContext.current
    val scan = rememberScanState()
    val cue = scan.cue
    when (cue) {
        ScanCue.Asking -> Text(JoinWords.ASKING_CAMERA, style = HqType.Body, color = Mts.InkMuted)
        ScanCue.Denied -> {
            Text(PairingWords.CAMERA_NEEDED, style = HqType.Body, color = Mts.InkMuted)
            GreenPill(PairingWords.OPEN_SETTINGS) { openCameraSettings(context) }
        }
        ScanCue.CameraFailed -> {
            Text(PairingWords.CAMERA_FAILED, style = HqType.Body, color = Mts.InkMuted)
            GreenPill(PairingWords.TRY_AGAIN) { scan.tryAgain() }
        }
        ScanCue.Looking, ScanCue.NothingRead -> {
            Text(if (cue == ScanCue.NothingRead) PairingWords.SCAN_SLOW else JoinWords.SCAN_HELP, style = HqType.Body, color = Mts.InkMuted)
            join.line?.let { Message(it) }
            androidx.compose.runtime.key(scan.attempt) {
                Box(Modifier.fillMaxWidth().height(320.dp).clip(RoundedCornerShape(12.dp))) {
                    QrScanner(Modifier.fillMaxWidth().height(320.dp).testTag("join-scanner"), onFailed = { scan.cameraFailed = true }) {
                        scan.reads += 1
                        actions.onCode(it)
                    }
                }
            }
        }
    }
    OutlinePill(JoinWords.PASTE) { actions.onMode(JoinMode.Paste) }
}
