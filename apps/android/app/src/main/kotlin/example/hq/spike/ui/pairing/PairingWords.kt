package example.hq.spike.ui.pairing

import example.hq.spike.bridge.BridgePeer
import example.hq.spike.bridge.BridgeState
import example.hq.spike.bridge.FollowState
import example.hq.spike.bridge.TicketEnd
import example.hq.spike.bridge.TicketShow

/** The words of the pairing screens. Pure, so each sentence is tested from the state that makes it. */
object PairingWords {
    const val TITLE = "Pair a device"
    const val INTRO = "The bridge is built into HQ. There is nothing else to install and no account to make. A device you pair connects to this phone directly and encrypted. Only devices you pair here can."
    const val SHOW_TITLE = "Show a code"
    const val SHOW_HELP = "On the other device, scan this code, or paste the link."
    const val ADD_PHONE = "Add a phone"
    const val SHOW_HELP_PHONE = "On the new phone, scan this code, or paste the link. Then type here the six digits it shows. That one step also lets it show this HQ."
    const val DIGITS_HELP_SHOW = "Type these six digits on the other phone. It pairs only if they match, and then this phone opens its HQ."
    const val ADDED_LINE = "It will open this HQ in a moment. HQ restarts once for that."
    const val OPENING_ITS_HQ = "Opening its HQ. It restarts once to let this phone in, which can take a minute."
    const val SCAN_TITLE = "Scan a code"
    const val SCAN_HELP = "Point the camera at the code on the other device."
    const val NOT_OURS = "That is not an HQ pairing code."
    const val GIFT_CODE = "This code shares access to an AI service. HQ on this phone is already set up, so nothing was changed."
    const val FINISH_FIRST = "Finish or cancel the pairing you are in before opening another link."
    const val NOT_REMOVED = "Could not remove it. Pairing is off. Switch it on and try again."
    const val CAMERA_NEEDED = "Scanning needs the camera. Allow it in the phone's settings, or paste the link instead."
    const val OPEN_SETTINGS = "Open settings"
    const val CAMERA_FAILED = "The camera did not start. Close any app that is using it, then try again. Or paste the link instead."
    const val TRY_AGAIN = "Try again"
    const val SCAN_SLOW = "No code read yet. Hold the phone steady, a hand's width from the other screen, with the whole code in view. Or paste the link instead."
    const val PASTE_FROM_CLIPBOARD = "Paste what I copied"
    const val CLIPBOARD_EMPTY = "Nothing copied yet. On the other phone, press Copy under the code, then send it here."
    const val LINK_USED = "This link was already used to pair. A code works once, and only while the other phone shows it. Ask that phone for a new code."
    const val LINK_REPEATED = "This is the same link as your last try. If it fails again, ask the other phone for a new code."
    const val CONFIRM_TITLE = "Pair with another device?"
    const val CONFIRM_BODY = "A link asks this phone to pair with another device. Go on only if you just showed this code on a device of yours. Anyone can send you a link like this."
    const val PASTE_TITLE = "Paste a link"
    const val PASTE_HINT = "hqpair://ticket/…"
    const val DIGITS_HELP = "Type these six digits on the other device. It pairs only if they match."
    const val TYPE_HELP = "Type the six digits it shows."
    const val BATTERY_NOTICE = "Android may stop this phone from answering after it has been asleep for a long time. Turn off battery optimisation for AgentHQ to prevent that."
    const val BATTERY_BUTTON = "Open battery settings"
    const val EDGE_TITLE = "Public address"
    const val EDGE_INTRO = "An HQ edge gives this phone a public name, so a service such as Claude or ChatGPT can reach it with this phone's own certificate. The edge carries encrypted traffic and cannot read it."
    const val EDGE_NONE = "Not registered with an edge."
    const val EDGE_REGISTER = "Register with an edge"
    const val EDGE_REPLACE = "Register with a different edge"
    const val EDGE_FORGET = "Remove from the edge"
    const val EDGE_FORGET_TITLE = "Remove this phone from the edge?"
    const val EDGE_FORGET_BODY = "Its public name stops working, and so does anything that uses it, such as a connected app. To come back you need a new link from the edge."
    const val EDGE_FORGET_KEEP = "Keep it"
    const val EDGE_PASTE_HELP = "On the edge machine run hq edge invite, then paste the link it shows."
    const val EDGE_DIGITS_HELP = "Type these six digits on the edge machine. It registers this phone only if they match."
    const val EDGE_NOT_LINK = "That is not an edge invitation link."
    const val EDGE_NOT_FORGOTTEN = "Could not remove it. Pairing is off. Switch it on and try again."
    const val EDGE_ADD = "Add a second edge"
    const val EDGE_ADDED = "Added. If one edge stops, this phone's website is still reached through the other."
    const val MAX_FURTHER_EDGES = 2
    fun edgeAlsoLine(hostname: String): String = "Also reached at $hostname."
    const val SITE_ON = "Serve a website"
    const val SITE_STOP = "Stop serving the website"
    const val SITE_TITLE = "Serve a website from this phone?"
    const val SITE_HELP = "Give the name people will type and the port your website's program uses on this phone. The name must point at your edge, and the edge must list this phone for it."
    const val SITE_NAME_HINT = "www.example.com"
    const val SITE_PORT_HINT = "Port, such as 8080"
    const val SITE_DEFAULT_PORT = "8080"
    const val SITE_TERMS = "Anyone on the internet can then open it. This phone gets a certificate for the name from Let's Encrypt, which accepts the Let's Encrypt subscriber agreement for you."
    const val SITE_YES = "Serve it"
    const val SITE_CANCEL = "Cancel"
    const val SITE_MAX_CHARS = 253
    private const val MAX_PORT = 65535

    fun siteLine(site: example.hq.spike.bridge.SiteInfo): String = "Serving ${site.domain} from port ${site.port} on this phone, while paired devices are on."

    /** The port the text names, or null. */
    fun sitePort(text: String): Int? = text.trim().toIntOrNull()?.takeIf { it in 1..MAX_PORT }

    /** True when there is a name to serve and a port to serve it from; HQ checks both properly. */
    fun siteReady(name: String, port: String): Boolean = '.' in name.trim() && sitePort(port) != null

    const val CONNECTOR_ON = "Let other apps connect here"
    const val CONNECTOR_OFF = "Stop apps connecting"
    const val CONNECTOR_TITLE = "Let other apps connect to this phone?"
    const val CONNECTOR_TERMS = "This phone will get its own security certificate for its public name from Let's Encrypt, which accepts the Let's Encrypt subscriber agreement for you. HQ restarts. Nothing connects until you allow a connection yourself, and you choose what each app may do."
    const val CONNECTOR_YES = "Turn on"
    const val CONNECTOR_NO = "Cancel"
    const val CONNECTOR_ADD = "In Claude, ChatGPT or Gemini, add this address as a custom connector. Then press Allow a new connection here and Connect in that app:"
    const val FINISH_OPEN = "Finish a connection"
    const val FINISH_TITLE = "Finish connecting an app"
    const val FINISH_HINT = "http://127.0.0.1/…"
    const val FINISH_BODY = "After you press Connect in the other app, your browser lands on an address starting with http://127.0.0.1 that shows an error or another page. Copy that whole address and paste it here."
    const val FINISH_BAD = "That is not a connection address. It should start with http://127.0.0.1 and contain /oauth/authorize."
    const val FINISH_GO = "Continue"
    const val RETURN_TITLE = "Approved"
    const val FOLLOW_TITLE = "Its HQ"
    const val FOLLOW_START = "Show its HQ here"
    const val FOLLOW_OPEN = "Open its HQ"
    const val FOLLOW_STOP = "Show this phone's own HQ"
    const val FOLLOW_ALLOW = "Let it show this HQ"
    const val FOLLOW_ALLOWED_STOP = "Stop letting it"
    const val FACTS_ALLOW = "Let it see how this phone is"
    const val FACTS_ALLOWED_STOP = "Stop letting it see"
    const val APPS_ALLOW = "Let it see which apps are on this phone"
    const val APPS_ALLOWED_STOP = "Stop letting it see the apps"
    const val APPS_ALLOWED_LINE = "That device can ask which apps you used lately or have installed here, by name. Banks, wallets and password managers never appear, and nothing is kept. The connection restarts once when you change this."
    const val HOTSPOT_ALLOW = "Let it switch the hotspot on this phone"
    const val HOTSPOT_ALLOWED_STOP = "Stop letting it switch the hotspot"
    const val HOTSPOT_ALLOWED_LINE = "You can ask the HQ on that device to turn this phone's hotspot on or off from anywhere. It needs 'Modify system settings' (Permissions and privacy, Power cuts). The connection restarts once when you change this."
    const val FACTS_ALLOWED_LINE = "That device can ask this phone's battery, storage, memory, heat and network. Nothing else, and no app list. The connection restarts once when you change this."
    const val FOLLOW_ALLOWED_LINE = "This phone gives its HQ sign-in to that phone and no other. HQ restarts once when you change this."
    const val COPY_ALLOW = "Let it keep a copy of HQ"
    const val COPY_ALLOWED_STOP = "Stop letting it keep a copy"
    const val COPY_ALLOWED_LINE = "That device keeps a live copy of your Vault. A phone does it while it shows this HQ."
    const val COPY_ASK_TITLE = "Let it keep a copy of HQ?"
    const val COPY_ASK_BODY = "It will keep your whole Vault, about a minute behind, and can open it and become the HQ without your backup words. Do this only for a device you keep with you. Stopping ends new copies, but what it already holds stays on it."
    const val COPY_ASK_GO = "Let it"
    const val FOLLOW_NOT_SENT = "Could not change that. Pairing is off. Switch it on and try again."
    const val FOLLOW_ASKING = "Asking that phone for its HQ. It has to be on, paired, and have said it may show its HQ here."
    const val FOLLOW_IDLE = "This phone shows its own HQ."
    const val FOLLOW_FRONT_TITLE = "Your HQ"
    const val FOLLOW_WORDS_COPIED = "Your words are copied, so paste them into the chat."
    const val FOLLOW_FRONT_OWN = "Use this phone's own HQ for now"
    const val MOVE_BUTTON = "Move HQ to this phone"
    const val MOVE_TITLE = "Move HQ to this phone?"
    const val MOVE_WARNING = "The other phone turns its HQ down and takes a last backup, then this phone replaces what it has with that backup and runs HQ. Nothing written before the move is lost. The other phone then shows this one. Type the seven backup words to open the backup. They are used once and not kept."
    const val MOVE_START = "Starting the move."
    const val TAKEOVER_BUTTON = "Make this phone the HQ"
    const val TAKEOVER_TITLE = "Make this phone the HQ?"
    const val TAKEOVER_WARNING = "This replaces what is on this phone with the last copy it holds of that HQ, and then runs HQ here. Anything written there after that copy stays on that phone. Do it when the other phone is off: if it is still running, it turns its HQ down when it next hears from this one. Connected apps such as Claude stay on hold until you turn them back on, and HQ asks again before doing what you had always allowed. Type the seven backup words to open the copy. They are used once and not kept."
    const val TAKEOVER_HINT = "Seven backup words"

    /** The take-over dialog when this phone keeps a live copy: nothing to type. */
    fun liveTakeOverWarning(atMs: Long, nowMs: Long): String =
        "This replaces what is on this phone with the live copy it keeps of that HQ, ${liveAge(atMs, nowMs)}, and then runs HQ here. Anything written there after that stays on that phone. Do it when the other phone is off: if it is still running, it turns its HQ down when it next hears from this one. Once it is back, it keeps a live copy of this one. Connected apps such as Claude stay on hold until you turn them back on, and HQ asks again before doing what you had always allowed."

    const val MOVE_LEAVES_LOCKBOX = "Logins and keys in the Lockbox stay on that phone."
    const val NO_AI_KEY = "This phone has no AI key of its own, so HQ may not be able to answer here until you add one in Settings."

    /** What a move would not bring, said before it happens. */
    fun moveGaps(hasModelKey: Boolean): String = if (hasModelKey) MOVE_LEAVES_LOCKBOX else "$MOVE_LEAVES_LOCKBOX $NO_AI_KEY"

    /** How old the live copy is, in the same words as a backup's age. */
    fun liveAge(atMs: Long, nowMs: Long): String = example.hq.spike.bridge.Takeover.ageWordsFor(atMs / 1000, nowMs)

    fun liveLine(atMs: Long, nowMs: Long): String = "Live copy of that HQ kept here: ${liveAge(atMs, nowMs)}."
    const val TAKEOVER_GO = "Make it the HQ"
    const val TAKEOVER_WORKING = "Opening the copy. This can take a minute."
    const val TAKEOVER_DONE = "This phone is the HQ now."
    const val ADVICE_TITLE = "Your other phone's HQ needs a look"
    const val MOVED_AWAY_TITLE = "HQ now runs on your other phone"
    const val MOVED_AWAY_BODY = "This phone turned its HQ down so only one runs. A last backup of what was here was kept."
    const val MOVED_AWAY_NO_BACKUP = "This phone turned its HQ down so only one runs. A last backup of what was here could not be made:"
    const val WARM_NONE = "No copy of that HQ is held here yet. One is fetched when this phone is on Wi-Fi or a charger."

    /** How old the held copy is, or what is wrong with getting one, in plain words. */
    fun warmLine(warm: example.hq.spike.bridge.WarmState?, nowMs: Long): String {
        if (warm == null || warm.name == null) return warm?.error?.let { "$WARM_NONE ($it)" } ?: WARM_NONE
        val age = example.hq.spike.bridge.Takeover.ageWordsFor(warm.modifiedSec, nowMs)
        return "Copy of that HQ held here: $age." + heldWords(warm.held) + (warm.error?.let { " The last try to get a newer one failed: $it" } ?: "")
    }

    private fun heldWords(why: String?): String = when (why) {
        "mobile_data" -> " The other phone is on mobile data, so it is not making newer copies."
        "backups_off" -> " Backups are off on the other phone, so there is no newer copy to make. Turn them on there."
        "disk_full" -> " The other phone is too full to make a newer copy."
        else -> ""
    }

    /** What the follow page says while the other phone's HQ is not on screen yet. */
    fun followLine(f: example.hq.spike.bridge.FollowState): String = when (f) {
        is example.hq.spike.bridge.FollowState.Failed -> f.why
        is example.hq.spike.bridge.FollowState.Asking, is example.hq.spike.bridge.FollowState.Showing -> FOLLOW_ASKING
        example.hq.spike.bridge.FollowState.Idle -> FOLLOW_IDLE
    }
    const val RETURN_BODY = "Open this address in the browser where you pressed Connect to finish. It works once."
    const val RETURN_COPY = "Copy the address"
    const val RETURN_SHARE = "Send it to another device"
    const val CONNECTOR_ALLOW = "Allow a new connection"
    const val CONNECTOR_CLOSE = "Close the window"
    const val CONNECTOR_CONNECTED = "Connected"
    const val CONNECTOR_DISCONNECT = "Disconnect"
    const val CONNECTOR_RESUME = "Turn back on"
    const val CONNECTOR_HELD = "Apps on hold cannot reach HQ until you turn them back on. They were put on hold because HQ was moved or restored, and a copy cannot know what you disconnected after it was made."
    const val CONNECTOR_NONE_CONNECTED = "Nothing is connected yet."
    const val CONNECTOR_CHANGE = "To change what one may do, open Activity in Settings, then Who can get in."

    fun connectorWindow(untilMs: Long): String = "Open until ${java.text.DateFormat.getTimeInstance(java.text.DateFormat.SHORT).format(java.util.Date(untilMs))}. Press Connect in the other app now. It takes one connection."
    fun grantLine(g: example.hq.spike.bridge.ConnectorGrant, now: Long): String {
        val used = g.lastUsedAt?.let { agoText(now - it * 1_000L) } ?: "never used"
        val state = if (g.held) "on hold" else used
        return "${g.label.ifBlank { g.client.ifBlank { "An app" } }} · ${g.scope.replace('_', ' ')} · $state"
    }
    private fun agoText(ms: Long): String = when {
        ms < 60_000L -> "used just now"
        ms < 3_600_000L -> "used ${ms / 60_000L} min ago"
        ms < 86_400_000L -> "used ${ms / 3_600_000L} h ago"
        else -> "used ${ms / 86_400_000L} d ago"
    }
    const val CONNECTOR_NOT_SENT = "Could not reach HQ. Pairing is off. Switch it on and try again."
    const val DIGITS_LENGTH = 6

    fun edgeLine(info: example.hq.spike.bridge.EdgeInfo?): String = if (info == null) EDGE_NONE else "Reached at ${info.hostname}."
    fun edgeDone(info: example.hq.spike.bridge.EdgeInfo?): String = "Registered. This phone is reached at ${info?.hostname.orEmpty()}."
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
        "default" -> DEFAULT_RELAY_LINE
        else -> "Using your relay."
    }

    const val NO_RELAY_LINE = "Direct only: no relay. Some mobile networks block that, and a new Wi-Fi can lose the other device. If pairing or reconnecting fails, switch the relay back on below."
    const val DEFAULT_RELAY_LINE = "Using n0's public relays. They carry only encrypted traffic, and n0 can see IP addresses and timing."
    const val RELAY_TITLE = "Relay"
    const val RELAY_CHANGE = "Change"
    const val RELAY_SAVE = "Save"
    const val RELAY_CANCEL = "Cancel"
    const val RELAY_HELP = "Leave it empty for n0's public relays, which keep devices reachable across networks. Type none to connect directly only, or give the address of a relay you run."
    const val RELAY_HINT = "https://relay.example.com"
    const val RELAY_BAD = "Use an address that starts with https:// and has no spaces, none, or leave it empty."
    const val RELAY_MAX_CHARS = 200

    /** The current choice for the row: the default, direct only or the relay's host. */
    fun relayValue(relay: String): String = if (relay == "none") "None, direct only" else if (relay == "default") "n0's public relays" else relay.removePrefix("https://").substringBefore('/')

    /** Why a pairing failed. With no relay set, it also says that may be the cause and what the owner can do. */
    fun joinFailed(why: String, relay: String?): String =
        if (relay == "none") "$why Relays are off, and some mobile networks block direct connections. Go back and switch the relay back on." else why

    fun countdown(msLeft: Long): String {
        val total = (msLeft.coerceAtLeast(0) + MS_PER_SEC - 1) / MS_PER_SEC
        return "%d:%02d".format(total / SECONDS_PER_MINUTE, total % SECONDS_PER_MINUTE)
    }

    fun wants(name: String, joiner: String, show: Boolean = false): String =
        "“${name.ifBlank { "A device" }}” (${PairLink.shortId(joiner)}) wants to pair. $TYPE_HELP" +
            if (show) " This also lets it show your HQ: your chat and notes." else ""

    fun ended(e: TicketEnd, show: TicketShow? = null): String = when (e) {
        TicketEnd.Paired -> when (show) {
            null -> "Paired."
            TicketShow.Allowed -> "Paired. $ADDED_LINE"
            is TicketShow.Refused -> "Paired, but it was not let show this HQ: ${show.why}"
        }
        TicketEnd.Declined -> "The digits did not match, so nothing was paired. Show a new code to try again."
        TicketEnd.TooLate -> "The other device gave up waiting. Show a new code to try again."
        TicketEnd.Expired -> "The code ran out. Show a new one."
        TicketEnd.Failed -> "Could not make a code. Try again."
    }

    fun joined(name: String, id: String, show: Boolean = false, follow: FollowState = FollowState.Idle): String {
        val who = "Paired with “${name.ifBlank { "a device" }}” (${PairLink.shortId(id)})."
        if (!show) return "$who Check that this is the device you meant."
        return when (follow) {
            is FollowState.Failed -> "$who But its HQ did not open: ${follow.why} You can try again from its row under Pair a device."
            else -> "$who $OPENING_ITS_HQ"
        }
    }

    fun peerLine(p: BridgePeer, nowSecs: Long): String {
        val seen = p.lastSeenAt?.let { "seen ${ago(nowSecs - it)}" } ?: "not seen yet"
        val link = when (p.quantumSafe) {
            true -> " · quantum-safe link"
            false -> " · older link, update HQ there"
            null -> ""
        }
        return "${PairLink.shortId(p.id)} · $seen$link"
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
