package example.hq.spike.bridge

/** A ticket this phone shows. [endsAt] is a wall-clock time in milliseconds, so the screen can count down. */
data class OpenTicket(val link: String, val endsAt: Long, val show: Boolean = false)

data class WaitingRequest(val joiner: String, val name: String, val endsAt: Long)

sealed interface JoinState {
    data object Idle : JoinState
    data object Connecting : JoinState
    /** Connected: the person types these on the other device. */
    data class ShowDigits(val value: String, val show: Boolean = false) : JoinState
    /** [show]: this phone is opening the other phone's HQ now. */
    data class Done(val id: String, val name: String, val show: Boolean = false) : JoinState
    data class Failed(val why: String) : JoinState
}

/** Why model access did not arrive. The screen picks its plain words from this. */
enum class GiftFailure { Keyed, BadLink, Unreachable, Refused, Declined, BadKey, NotSaved, Stopped, Other;
    companion object {
        fun of(reason: String): GiftFailure = when (reason) {
            "keyed" -> Keyed
            "bad_link" -> BadLink
            "unreachable" -> Unreachable
            "refused" -> Refused
            "declined" -> Declined
            "bad_key" -> BadKey
            else -> Other
        }
    }
}

/** Receiving model access from someone the person trusts. Never holds the key. */
sealed interface GiftState {
    data object Idle : GiftState
    data object Connecting : GiftState
    data class ShowDigits(val value: String) : GiftState
    data class Checking(val from: String) : GiftState
    /** The key passed and is being sealed on this phone. */
    data class Saving(val from: String) : GiftState
    data class Done(val from: String, val model: String) : GiftState
    data class Failed(val reason: GiftFailure, val why: String) : GiftState

    val inFlight: Boolean get() = this is Connecting || this is ShowDigits || this is Checking || this is Saving
}

/**
 * Connecting a Copilot seat, personal or an organization's. Never holds the token. [Failed] carries hq's own sentences:
 * what happened, and the one thing to do next.
 */
sealed interface CopilotState {
    data object Idle : CopilotState
    /** Asked; waiting for the bridge to start and for GitHub to give a code. */
    data object Starting : CopilotState
    /** Show [userCode] and the page; [endsAt] is a wall-clock time in milliseconds, so the screen can count down. */
    data class Code(val userCode: String, val verificationUri: String, val endsAt: Long) : CopilotState
    data object Checking : CopilotState
    /** The seat works and the token is being sealed on this phone. */
    data class Saving(val line: String, val model: String) : CopilotState
    data class Done(val line: String, val model: String) : CopilotState
    data class Failed(val reason: String, val message: String, val next: String) : CopilotState

    val inFlight: Boolean get() = this is Starting || this is Code || this is Checking || this is Saving
}

/** Registering this phone with an `hq edge`, which gives it a public name. */
sealed interface EdgeState {
    data object Idle : EdgeState
    data object Connecting : EdgeState
    /** The person types these on the edge machine. */
    data class ShowDigits(val value: String) : EdgeState
    data class Failed(val why: String) : EdgeState

    val inFlight: Boolean get() = this is Connecting || this is ShowDigits
}

/** The edge this phone is registered with. [hostname] is the public name the phone is reached at. */
data class EdgeInfo(val domain: String, val hostname: String, val relay: String?)

/** A website this phone serves at [domain] from [port] on itself. */
data class SiteInfo(val domain: String, val port: Int)

/** Where the Claude connector stands this session. Not remembered: the app asks again after a restart. */
data class ConnectorInfo(val publicUrl: String?, val armedUntilMs: Long?, val grants: List<ConnectorGrant>) {
    fun armed(now: Long): Boolean = armedUntilMs != null && armedUntilMs > now
}

/** Showing another paired phone's HQ on this phone. Never holds the sign-in: that is in [FollowSession], in memory only. */
sealed interface FollowState {
    data object Idle : FollowState
    /** Asked the hub [id] for its sign-in; waiting for the bridge to start or the hub to answer. */
    data class Asking(val id: String) : FollowState
    /** A loopback [port] on this phone reaches the hub [id]'s web app. */
    data class Showing(val id: String, val port: Int) : FollowState
    data class Failed(val why: String) : FollowState
}

/** The copy of the shown HQ this phone holds: its file name, when the hub wrote it (seconds), and the last trouble getting a newer one. */
/** [held] is why the other phone made no newer copy (`mobile_data`, `backups_off`, `disk_full`), when it said. */
data class WarmState(val name: String?, val modifiedSec: Long, val error: String?, val seq: Int = 0, val held: String? = null)

/** A move the owner is advised to make: [go] is `hand_over` (the hub is up and low) or `take_over` (it is off or gone). */
data class HubAdviceNow(val go: String, val text: String)

/** Asking the phone that holds HQ to let go of it, for a planned move. */
sealed interface HandoverState {
    data object Idle : HandoverState
    data object Asking : HandoverState
    data object Granted : HandoverState
    data class Refused(val why: String) : HandoverState
}

/** Everything the pairing screens show about the bridge process. */
data class BridgeState(
    val enabled: Boolean = false,
    val running: Boolean = false,
    val deviceId: String? = null,
    val relay: String? = null,
    val ticket: OpenTicket? = null,
    val request: WaitingRequest? = null,
    /** How the last ticket ended, until a new one opens. */
    val ticketEnd: TicketEnd? = null,
    /** For a ticket made for adding a phone that paired: whether the phone may show this HQ, and why not. Null for any other ticket. */
    val ticketShow: TicketShow? = null,
    val join: JoinState = JoinState.Idle,
    val peers: List<BridgePeer>? = null,
    val gift: GiftState = GiftState.Idle,
    val copilot: CopilotState = CopilotState.Idle,
    val edge: EdgeState = EdgeState.Idle,
    /** Null until the bridge has said, or when no edge is recorded. */
    val edgeInfo: EdgeInfo? = null,
    /** The names this phone is reached at through further edges. */
    val edgeAlso: List<String> = emptyList(),
    /** Null until the bridge has said, or when no website is served. */
    val site: SiteInfo? = null,
    val connector: ConnectorInfo? = null,
    val follow: FollowState = FollowState.Idle,
    /** The paired phones the owner let show this HQ, as this phone last asked for. */
    val followers: Set<String> = emptySet(),
    /** The paired devices the owner let ask how this phone is, as this phone last asked for. */
    val factsPeers: Set<String> = emptySet(),
    /** The paired devices the owner let ask which apps this phone has, as this phone last asked for. */
    val appsPeers: Set<String> = emptySet(),
    /** Paired devices let switch this phone's hotspot since the app started. */
    val hotspotPeers: Set<String> = emptySet(),
    val warm: WarmState? = null,
    val handover: HandoverState = HandoverState.Idle,
    /** What the shown hub's state calls for, in plain words, until it is withdrawn or the hub is no longer shown. */
    val advice: HubAdviceNow? = null,
    /** How the shown hub is reached, as the bridge last said. */
    val link: BridgeEvent.FollowLink? = null,
    val line: String? = null,
    val lineIsError: Boolean = false,
)

enum class TicketEnd { Paired, Declined, TooLate, Expired, Failed }

/** Whether the phone that paired on an add-a-phone code may show this HQ. */
sealed interface TicketShow {
    data object Allowed : TicketShow
    data class Refused(val why: String) : TicketShow
}

/** Folds what `hq bridge run` says into what the screens show. Pure, so each step is tested. */
object BridgeReducer {
    fun reduce(s: BridgeState, e: BridgeEvent, now: Long): BridgeState = when (e) {
        is BridgeEvent.Ready -> s.copy(running = true, deviceId = e.id, relay = e.relay, line = null, lineIsError = false)
        is BridgeEvent.Ticket -> s.copy(ticket = OpenTicket(e.link, now + e.expiresInSecs * MS_PER_SEC, e.show), request = null, ticketEnd = null, ticketShow = null, line = null, lineIsError = false)
        is BridgeEvent.Request -> s.copy(request = WaitingRequest(e.joiner, e.name, now + e.windowSecs * MS_PER_SEC))
        is BridgeEvent.Decision -> s.copy(
            request = null,
            ticketEnd = when (e.result) {
                "paired" -> TicketEnd.Paired
                "too_late" -> TicketEnd.TooLate
                else -> TicketEnd.Declined
            },
        )
        is BridgeEvent.TicketClosed -> s.copy(
            ticket = null, request = null,
            // The device can be on the list after "too late" was said; the end of the ticket has the last word.
            ticketEnd = if (e.paired) TicketEnd.Paired else s.ticketEnd ?: TicketEnd.Expired,
            ticketShow = when {
                !e.paired || e.show == null -> s.ticketShow
                e.show -> TicketShow.Allowed
                else -> TicketShow.Refused(e.showWhy ?: SHOW_REFUSED)
            },
        )
        is BridgeEvent.Digits -> s.copy(join = JoinState.ShowDigits(e.value, e.show))
        is BridgeEvent.Joined -> s.copy(join = JoinState.Done(e.id, e.name, e.show), line = null, lineIsError = false)
        is BridgeEvent.JoinFailed -> s.copy(join = JoinState.Failed(e.why))
        is BridgeEvent.Peers -> s.copy(peers = e.peers)
        is BridgeEvent.Revoked -> s.copy(peers = s.peers?.filterNot { it.id == e.id }, line = if (e.changed) "${s.peers?.firstOrNull { it.id == e.id }?.name?.ifBlank { null } ?: "Device"} removed." else "That device was already removed.", lineIsError = false)
        is BridgeEvent.Failed -> when (e.cmd) {
            // These two have a screen waiting for an answer that will not come, so they end it.
            "join" -> s.copy(join = JoinState.Failed(e.message))
            "edge_register" -> s.copy(edge = EdgeState.Failed(e.message))
            "open" -> s.copy(ticket = null, ticketEnd = TicketEnd.Failed, line = e.message, lineIsError = true)
            "provision_receive" -> s.copy(gift = GiftState.Failed(GiftFailure.Other, e.message))
            // The key is sealed; only the giver's model could not be written, so HQ starts on the provider's usual one.
            "provision_saved" -> s.copy(gift = GiftState.Done((s.gift as? GiftState.Saving)?.from.orEmpty(), ""))
            "copilot_signin" -> s.copy(copilot = CopilotState.Failed("other", e.message, COPILOT_TRY_AGAIN))
            // The token is sealed; only the model could not be written, so HQ keeps the one it had.
            "copilot_saved" -> s.copy(copilot = CopilotState.Done((s.copilot as? CopilotState.Saving)?.line.orEmpty(), ""))
            "follow_request" -> s.copy(follow = FollowState.Failed(e.message))
            "warm_pull" -> s.copy(warm = (s.warm ?: WarmState(null, 0, null)).let { it.copy(error = e.message, seq = it.seq + 1) })
            "handover_request" -> s.copy(handover = HandoverState.Refused(e.message))
            else -> s.copy(line = e.message, lineIsError = true)
        }
        is BridgeEvent.ProvisionDigits -> s.copy(gift = GiftState.ShowDigits(e.value))
        is BridgeEvent.ProvisionChecking -> s.copy(gift = GiftState.Checking(e.from))
        is BridgeEvent.ProvisionGiven -> s.copy(gift = GiftState.Saving(e.from))
        is BridgeEvent.ProvisionDone -> s.copy(gift = GiftState.Done((s.gift as? GiftState.Saving)?.from.orEmpty(), e.model))
        is BridgeEvent.ProvisionFailed -> s.copy(gift = GiftState.Failed(GiftFailure.of(e.reason), e.why))
        is BridgeEvent.CopilotCode -> s.copy(copilot = CopilotState.Code(e.userCode, e.verificationUri, now + e.expiresInSecs * MS_PER_SEC))
        BridgeEvent.CopilotChecking -> s.copy(copilot = CopilotState.Checking)
        is BridgeEvent.CopilotGiven -> s.copy(copilot = CopilotState.Saving(e.line, e.model))
        is BridgeEvent.CopilotDone -> {
            val saving = s.copilot as? CopilotState.Saving
            s.copy(copilot = CopilotState.Done(saving?.line.orEmpty(), e.model.ifBlank { saving?.model.orEmpty() }))
        }
        is BridgeEvent.CopilotFailed -> s.copy(copilot = CopilotState.Failed(e.reason, e.message, e.next))
        is BridgeEvent.EdgeDigits -> s.copy(edge = EdgeState.ShowDigits(e.value))
        is BridgeEvent.EdgeRegistered -> s.copy(edge = EdgeState.Idle, edgeInfo = EdgeInfo(e.domain, e.hostname, e.relay))
        is BridgeEvent.EdgeStatus -> s.copy(edgeInfo = if (e.registered) EdgeInfo(e.domain, e.hostname, e.relay) else null, edgeAlso = e.also)
        is BridgeEvent.EdgeAdded -> s.copy(edge = EdgeState.Idle, edgeAlso = (s.edgeAlso + e.hostname).distinct())
        is BridgeEvent.EdgeFailed -> s.copy(edge = EdgeState.Failed(e.why))
        is BridgeEvent.ConnectorEnabled -> s.copy(connector = ConnectorInfo(e.publicUrl, null, emptyList()), line = null, lineIsError = false)
        BridgeEvent.ConnectorDisabled -> s.copy(connector = null)
        // A connector that is configured off is the same to the screen as one never set up.
        is BridgeEvent.ConnectorStatus -> s.copy(connector = if (e.enabled) ConnectorInfo(e.publicUrl, e.armedUntil?.times(MS_PER_SEC), e.grants) else null)
        is BridgeEvent.ConnectorArmed -> s.copy(connector = s.connector?.copy(armedUntilMs = e.until * MS_PER_SEC))
        BridgeEvent.ConnectorDisarmed -> s.copy(connector = s.connector?.copy(armedUntilMs = null))
        is BridgeEvent.ConnectorRevoked -> s.copy(connector = s.connector?.let { c -> c.copy(grants = c.grants.filterNot { it.id == e.id }) })
        is BridgeEvent.ConnectorResumed -> s.copy(connector = s.connector?.let { c -> c.copy(grants = c.grants.map { if (e.changed && it.id == e.id) it.copy(held = false) else it }) })
        is BridgeEvent.ConnectorOff -> s.copy(connector = s.connector?.copy(armedUntilMs = null, grants = emptyList()))
        is BridgeEvent.EdgeForgotten -> s.copy(edge = EdgeState.Idle, edgeInfo = null, edgeAlso = emptyList())
        is BridgeEvent.Site -> s.copy(site = if (e.on) SiteInfo(e.domain, e.port) else null, line = null, lineIsError = false)
        is BridgeEvent.FollowAllowed -> s.copy(followers = if (e.allow) s.followers + e.id else s.followers - e.id)
        is BridgeEvent.StandbyAllowed -> s.copy(peers = s.peers?.map { if (it.id.equals(e.id, ignoreCase = true)) it.copy(keepsCopy = e.allow) else it })
        is BridgeEvent.FactsAllowed -> s.copy(factsPeers = if (e.allow) s.factsPeers + e.id else s.factsPeers - e.id)
        is BridgeEvent.AppsAllowed -> s.copy(appsPeers = if (e.allow) s.appsPeers + e.id else s.appsPeers - e.id)
        is BridgeEvent.HotspotAllowed -> s.copy(hotspotPeers = if (e.allow) s.hotspotPeers + e.id else s.hotspotPeers - e.id)
        is BridgeEvent.FollowGiven -> s.copy(follow = FollowState.Showing((s.follow as? FollowState.Asking)?.id.orEmpty(), e.port), link = null)
        is BridgeEvent.FollowStopped -> s.copy(follow = FollowState.Idle, advice = null, link = null)
        is BridgeEvent.FollowLink -> s.copy(link = e)
        is BridgeEvent.HubAdvice -> s.copy(advice = if (e.go == "none" || e.text.isBlank()) null else HubAdviceNow(e.go, e.text))
        is BridgeEvent.WarmCopy -> s.copy(warm = WarmState(e.name, e.modified, null, (s.warm?.seq ?: 0) + 1, e.held))
        is BridgeEvent.HandoverResult -> s.copy(handover = if (e.ok) HandoverState.Granted else HandoverState.Refused(e.reason.ifBlank { "That phone would not let go of HQ." }))
        BridgeEvent.HandoverAsked -> s
        is BridgeEvent.HubMoved -> s
        is BridgeEvent.Ping, is BridgeEvent.Keep -> s
        BridgeEvent.Bye -> s.copy(running = false, ticket = null, request = null)
    }

    /** The child ended: nothing it was showing is still true. */
    fun stopped(s: BridgeState): BridgeState = s.copy(
        running = false, ticket = null, request = null,
        // Nothing can be removed from a list the child is not there to change, and a join in flight is over.
        peers = null,
        join = if (s.join is JoinState.Connecting || s.join is JoinState.ShowDigits) JoinState.Failed(BRIDGE_STOPPED) else s.join,
        gift = if (s.gift.inFlight) GiftState.Failed(GiftFailure.Stopped, BRIDGE_STOPPED) else s.gift,
        edge = if (s.edge.inFlight) EdgeState.Failed(BRIDGE_STOPPED) else s.edge,
        copilot = if (s.copilot.inFlight) CopilotState.Failed("other", COPILOT_STOPPED, COPILOT_TRY_AGAIN) else s.copilot,
        // The port went with the child; the supervisor asks again when the bridge is back.
        follow = (s.follow as? FollowState.Showing)?.let { FollowState.Asking(it.id) } ?: s.follow,
    )

    /** A registration left on screen when its screen closed is no longer something to show. */
    fun resetEdge(s: BridgeState): BridgeState = s.copy(edge = EdgeState.Idle)

    /** A Copilot sign-in left on screen when its screen closed is no longer something to show. */
    fun resetCopilot(s: BridgeState): BridgeState = s.copy(copilot = CopilotState.Idle)

    const val COPILOT_STOPPED = "The connection to HQ stopped before the sign-in finished. Nothing changed."
    const val COPILOT_TRY_AGAIN = "Start again."

    /** A gift left on screen when its screen closed is no longer something to show. */
    fun resetGift(s: BridgeState): BridgeState = s.copy(gift = GiftState.Idle)

    const val BRIDGE_STOPPED = "Pairing stopped. Try again."
    const val SHOW_REFUSED = "It could not be let show this HQ."

    /** A join left running when its screen closed is no longer something to show. */
    fun resetJoin(s: BridgeState): BridgeState = s.copy(join = JoinState.Idle)

    private const val MS_PER_SEC = 1_000L
}
