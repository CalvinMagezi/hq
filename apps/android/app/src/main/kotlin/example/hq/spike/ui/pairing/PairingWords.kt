package example.hq.spike.ui.pairing

import example.hq.spike.bridge.BridgePeer
import example.hq.spike.bridge.BridgeState
import example.hq.spike.bridge.TicketEnd

/** The words of the pairing screens. Pure, so each sentence is tested from the state that makes it. */
object PairingWords {
    const val TITLE = "Pair a device"
    const val INTRO = "The bridge is built into HQ. There is nothing else to install and no account to make. A device you pair connects to this phone directly and encrypted. Only devices you pair here can."
    const val SHOW_TITLE = "Show a code"
    const val SHOW_HELP = "On the other device, scan this code, or paste the link."
    const val SCAN_TITLE = "Scan a code"
    const val SCAN_HELP = "Point the camera at the code on the other device."
    const val NOT_OURS = "That is not an HQ pairing code."
    const val GIFT_CODE = "This code shares access to an AI service. HQ on this phone is already set up, so nothing was changed."
    const val FINISH_FIRST = "Finish or cancel the pairing you are in before opening another link."
    const val NOT_REMOVED = "Could not remove it. Pairing is off. Switch it on and try again."
    const val CAMERA_NEEDED = "Scanning needs the camera. You can paste the link instead."
    const val CONFIRM_TITLE = "Pair with another device?"
    const val CONFIRM_BODY = "A link asks this phone to pair with another device. Go on only if you just showed this code on a device of yours. Anyone can send you a link like this."
    const val PASTE_TITLE = "Paste a link"
    const val PASTE_HINT = "hqpair://ticket/…"
    const val DIGITS_HELP = "Type these six digits on the other device. It pairs only if they match."
    const val TYPE_HELP = "Type the six digits it shows."
    const val BATTERY_NOTICE = "Android may stop this phone from answering after it has been asleep for a long time. Turn off battery optimisation for AgentHQ to prevent that."
    const val BATTERY_BUTTON = "Open battery settings"
    const val DIGITS_LENGTH = 6
    private const val SECONDS_PER_MINUTE = 60L
    private const val MS_PER_SEC = 1_000L
    private const val MINUTES_PER_HOUR = 60L
    private const val HOURS_PER_DAY = 24L

    fun switchLine(s: BridgeState): String = when {
        !s.enabled -> "Off. Nothing can reach this phone."
        !s.running -> "Starting…"
        else -> "On. Paired devices can reach this phone as ${PairLink.shortId(s.deviceId ?: "")}."
    }

    /** The battery notice is for a phone that is meant to be reached and that Android is allowed to pause. */
    fun showBatteryNotice(s: BridgeState, ignoringOptimisation: Boolean): Boolean = s.enabled && !ignoringOptimisation

    /** What the pairing page says about the relay. With none, it says what that costs and what to do about it. */
    fun relayLine(relay: String?): String? = when (relay) {
        null, "" -> null
        "none" -> NO_RELAY_LINE
        else -> "Using your relay."
    }

    const val NO_RELAY_LINE = "No relay is set, so devices connect directly. Some mobile networks block that. If pairing or reconnecting fails, add your own relay below."
    const val RELAY_TITLE = "Your own relay"
    const val RELAY_SET = "Add"
    const val RELAY_CHANGE = "Change"
    const val RELAY_SAVE = "Save"
    const val RELAY_CANCEL = "Cancel"
    const val RELAY_HELP = "Only if you run a relay yourself. Leave it empty to connect directly."
    const val RELAY_HINT = "https://relay.example.com"
    const val RELAY_BAD = "A relay address starts with https:// and has no spaces."
    const val RELAY_MAX_CHARS = 200

    /** The current choice for the row: "None" or the relay's host. */
    fun relayValue(relay: String): String = if (relay == "none") "None" else relay.removePrefix("https://").substringBefore('/')

    /** Why a pairing failed. With no relay set, it also says that may be the cause and what the owner can do. */
    fun joinFailed(why: String, relay: String?): String =
        if (relay == "none") "$why No relay is set, and some mobile networks block direct connections. Go back and add your own relay." else why

    fun countdown(msLeft: Long): String {
        val total = (msLeft.coerceAtLeast(0) + MS_PER_SEC - 1) / MS_PER_SEC
        return "%d:%02d".format(total / SECONDS_PER_MINUTE, total % SECONDS_PER_MINUTE)
    }

    fun wants(name: String, joiner: String): String = "“${name.ifBlank { "A device" }}” (${PairLink.shortId(joiner)}) wants to pair. $TYPE_HELP"

    fun ended(e: TicketEnd): String = when (e) {
        TicketEnd.Paired -> "Paired."
        TicketEnd.Declined -> "The digits did not match, so nothing was paired. Show a new code to try again."
        TicketEnd.TooLate -> "The other device gave up waiting. Show a new code to try again."
        TicketEnd.Expired -> "The code ran out. Show a new one."
        TicketEnd.Failed -> "Could not make a code. Try again."
    }

    fun joined(name: String, id: String): String = "Paired with “${name.ifBlank { "a device" }}” (${PairLink.shortId(id)}). Check that this is the device you meant."

    fun peerLine(p: BridgePeer, nowSecs: Long): String {
        val seen = p.lastSeenAt?.let { "seen ${ago(nowSecs - it)}" } ?: "not seen yet"
        return "${PairLink.shortId(p.id)} · $seen"
    }

    fun ago(secs: Long): String {
        val s = secs.coerceAtLeast(0)
        val minutes = s / SECONDS_PER_MINUTE
        val hours = minutes / MINUTES_PER_HOUR
        return when {
            s < SECONDS_PER_MINUTE -> "just now"
            minutes < MINUTES_PER_HOUR -> "$minutes min ago"
            hours < HOURS_PER_DAY -> "$hours h ago"
            else -> "${hours / HOURS_PER_DAY} d ago"
        }
    }


    /** Digits only, at most six: what a field may hold while the person types. */
    fun typed(text: String): String = text.filter(Char::isDigit).take(DIGITS_LENGTH)
}
