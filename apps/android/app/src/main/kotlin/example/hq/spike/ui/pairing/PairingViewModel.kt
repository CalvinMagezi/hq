package example.hq.spike.ui.pairing

import android.app.Application
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import example.hq.spike.KeyVault
import example.hq.spike.R
import example.hq.spike.bridge.BridgePeer
import example.hq.spike.bridge.BridgeState
import example.hq.spike.bridge.BridgeWire
import example.hq.spike.bridge.BridgeSupervisor
import example.hq.spike.bridge.EdgeState
import example.hq.spike.bridge.JoinState
import example.hq.spike.bridge.TicketEnd
import example.hq.spike.bridge.Handover
import example.hq.spike.bridge.MoveOutcome
import example.hq.spike.bridge.Takeover
import example.hq.spike.bridge.TakeoverOutcome
import example.hq.spike.data.HqServices
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

enum class PairingScreen { Home, Show, Scan, Paste, Confirm, Joining, Edge, Finish, Approve, Return, Follow }

internal enum class NoticeSource { Ui, Bridge }

internal data class ActiveNotice(val text: String, val isError: Boolean, val source: NoticeSource)

internal fun pickPairingNotice(ui: PairingUi, bridge: BridgeState): ActiveNotice? = when {
    bridge.line != null && bridge.lineIsError -> ActiveNotice(bridge.line, isError = true, NoticeSource.Bridge)
    ui.line != null && ui.lineIsError -> ActiveNotice(ui.line, isError = true, NoticeSource.Ui)
    ui.line != null -> ActiveNotice(ui.line, isError = false, NoticeSource.Ui)
    bridge.line != null -> ActiveNotice(bridge.line, isError = false, NoticeSource.Bridge)
    else -> null
}

data class PairingUi(
    val screen: PairingScreen = PairingScreen.Home,
    /** Digits typed for a device that waits to be paired. */
    val typed: String = "",
    /** The text of the paste field, or the link a confirmation screen asks about. */
    val link: String = "",
    val line: String? = null,
    val lineIsError: Boolean = false,
    val askRemove: BridgePeer? = null,
    val removeError: String? = null,
    /** The pending Claude request to approve (path and query on this phone), and where Claude goes once it is approved. */
    val entry: String? = null,
    val callback: String? = null,
    /** The link being joined is the one this screen tried last, which did not finish pairing. */
    val repeatLink: Boolean = false,
    /** The phone whose HQ this one is about to take over, while the owner types the backup words. */
    val takeOverAsk: BridgePeer? = null,
    val takingOver: Boolean = false,
    /** Why the last try changed nothing, shown in the dialog with the words still there to put right. */
    val takeOverError: String? = null,
    /** The dialog is for a planned move (the other phone is asked to let go) and not a take-over of a phone that is off. */
    val planned: Boolean = false,
    /** Where a planned move has got to, in plain words, while it runs. */
    val moveStep: String? = null,
    /** When the live copy this take-over would use was last current. Null: it uses a backup, which needs the words. */
    val liveCopyAtMs: Long? = null,
    /** False once this phone is known to have no AI key of its own, which a move would not bring. */
    val hasModelKey: Boolean = true,
    /** The device the owner is about to let keep a copy of this HQ, while the question is up. */
    val copyAsk: BridgePeer? = null,
    /** The edge screen is registering a further edge, beside the one on record. */
    val addingEdge: Boolean = false,
    /** The code on show is for a computer: it is shown as the line to run there, not as a picture. */
    val computer: Boolean = false,
)

/** A try that changed nothing leaves the dialog open with the reason in it; anything later closes it and says so on the screen. */
internal fun PairingUi.takeOverFailed(reason: String, unchanged: Boolean): PairingUi =
    if (unchanged) copy(takingOver = false, moveStep = null, takeOverError = reason)
    else copy(takingOver = false, takeOverAsk = null, moveStep = null, line = reason, lineIsError = true)

class PairingViewModel(app: Application) : AndroidViewModel(app) {
    val bridge: StateFlow<BridgeState> = BridgeSupervisor.state
    private val mutableUi = MutableStateFlow(PairingUi())
    val ui: StateFlow<PairingUi> = mutableUi.asStateFlow()

    private var wantsTicket = false
    /** The code on show is for adding a phone: the one that pairs on it also shows this HQ. */
    private var wantsShow = false
    /** The code asked for is for a computer, which may take longer to run its line. */
    private var wantsComputer = false
    private var ticketAsked = false
    private var pendingJoin: String? = null
    private var pendingEdge: String? = null
    /** The link of the last join, and the last one that paired, so a link that cannot work twice is said so. */
    private var lastLink: String? = null
    private var pairedLink: String? = null
    private var joinWasDone = false

    init {
        BridgeSupervisor.start(app)
        viewModelScope.launch { bridge.collect(::drive) }
    }

    /** Things the person asked for before the bridge was up happen as soon as it is. */
    private fun drive(b: BridgeState) {
        // Only the moment a join finishes counts: the finished state stays in view while the next join starts.
        val joinDone = b.join is JoinState.Done
        if (joinDone && !joinWasDone) pairedLink = lastLink
        joinWasDone = joinDone
        if (!b.running) {
            ticketAsked = false
            return
        }
        // The bridge could not make a code: ask again only when the person does.
        if (b.ticketEnd == TicketEnd.Failed) wantsTicket = false
        if (wantsTicket && !ticketAsked && b.ticket == null && b.ticketEnd == null) {
            ticketAsked = true
            val secs = if (wantsComputer) ComputerLine.TICKET_SECS else BridgeWire.DEFAULT_TICKET_SECS
            BridgeSupervisor.openTicket(show = wantsShow, ttlSecs = secs)
        }
        pendingEdge?.let {
            pendingEdge = null
            sendEdge(it, b)
        }
        pendingJoin?.let {
            pendingJoin = null
            BridgeSupervisor.join(it)
        }
    }

    /** Something live that a link from another app must not replace: a code on show, a device waiting for digits, a join under way. */
    private fun pairingInProgress(): Boolean {
        val b = bridge.value
        return b.ticket != null || b.request != null || b.join.inFlight() || pendingJoin != null
    }

    private fun runForPairing() {
        val app = getApplication<Application>()
        HqServices.ensureHubRunning(app)
        BridgeSupervisor.startForPairing(app)
    }

    fun setPairedDevices(on: Boolean) {
        val app = getApplication<Application>()
        if (on) {
            HqServices.ensureHubRunning(app)
            BridgeSupervisor.setEnabled(app, true)
        } else {
            BridgeSupervisor.setEnabled(app, false)
        }
    }

    fun go(screen: PairingScreen) {
        mutableUi.update { it.copy(screen = screen, line = null, lineIsError = false, typed = "", link = "", entry = null, callback = null, repeatLink = false, addingEdge = false, computer = false) }
        if (BridgeSupervisor.state.value.lineIsError) BridgeSupervisor.dismissLine()
    }

    /** Add a phone: one code, and the digits typed here also let that phone show this HQ. */
    fun addPhone() = showCode(show = true)

    /** Add a computer: a code with a longer life, shown as the line that installs HQ there and joins. */
    fun addComputer() = showCode(computer = true)

    /** From the notice about a device waiting for its digits: the screen they are typed on. It opens no new code. */
    fun showRequest() {
        val b = bridge.value
        // The request ended before the notice was tapped and no code is on show: there is nothing to type into.
        if (b.request == null && b.ticket == null && !wantsTicket) return
        go(PairingScreen.Show)
        // A code for a computer stays one: if the request runs out, the line is shown again and not the picture.
        mutableUi.update { it.copy(computer = wantsComputer) }
    }

    fun showCode(show: Boolean = false, computer: Boolean = false) {
        wantsTicket = true
        wantsShow = show
        wantsComputer = computer
        ticketAsked = false
        runForPairing()
        BridgeSupervisor.forgetTicketEnd()
        go(PairingScreen.Show)
        mutableUi.update { it.copy(computer = computer) }
        // A state that does not change (the bridge already up, no end to forget) emits nothing for `drive` to hear.
        drive(bridge.value)
    }

    fun typeDigits(text: String) = mutableUi.update { it.copy(typed = PairingWords.typed(text)) }

    fun submitDigits() {
        val typed = mutableUi.value.typed
        if (typed.length == PairingWords.DIGITS_LENGTH) BridgeSupervisor.submitDigits(typed)
        mutableUi.update { it.copy(typed = "") }
    }

    /** A plain notice from the screen itself, shown as an error line. */
    fun say(text: String) = mutableUi.update { it.copy(line = text, lineIsError = true) }

    fun editLink(text: String) = mutableUi.update { it.copy(link = text.take(PairLink.MAX_CHARS), line = null, lineIsError = false) }

    /** A link from outside the app: it is shown for the person to confirm, never followed. It does not replace a pairing in progress. */
    fun confirmLink(link: String) {
        if (pairingInProgress()) {
            mutableUi.update { it.copy(line = PairingWords.FINISH_FIRST, lineIsError = true) }
            return
        }
        val ok = PairLink.accept(link)
        if (ok != null && PairLink.isGift(ok)) {
            mutableUi.update { it.copy(screen = PairingScreen.Home, line = PairingWords.GIFT_CODE, lineIsError = true) }
            return
        }
        mutableUi.update { if (ok != null) it.copy(screen = PairingScreen.Confirm, link = ok, line = null, lineIsError = false) else it.copy(screen = PairingScreen.Home, line = PairingWords.NOT_OURS, lineIsError = true) }
    }

    /** The text of a scan or a paste. A code the person chose to scan or paste in this app starts at once. */
    fun joinText(text: String?) {
        val link = PairLink.accept(text)
        if (link != null && PairLink.isGift(link)) {
            mutableUi.update { it.copy(line = PairingWords.GIFT_CODE, lineIsError = true) }
            return
        }
        if (link == null) {
            mutableUi.update { it.copy(line = PairingWords.NOT_OURS, lineIsError = true) }
            return
        }
        startJoin(link)
    }

    fun startJoin(link: String) {
        // Only from where a code is taken: the scanner can read the same code twice before its screen is gone,
        // or once more after the person has left it.
        if (mutableUi.value.screen !in TAKES_A_CODE) return
        // A code works once. Telling the person now beats a wait and a timeout.
        if (link == pairedLink) {
            mutableUi.update { it.copy(line = PairingWords.LINK_USED, lineIsError = true) }
            return
        }
        val repeat = link == lastLink
        lastLink = link
        runForPairing()
        BridgeSupervisor.forgetJoin()
        if (BridgeSupervisor.state.value.running) BridgeSupervisor.join(link) else pendingJoin = link
        mutableUi.update { it.copy(screen = PairingScreen.Joining, link = "", line = null, lineIsError = false, repeatLink = repeat) }
    }

    /** The link of `hq edge invite`, pasted. A pairing code for a person or a gift is not one, so it is refused here. */
    fun registerEdge(text: String?) {
        val link = PairLink.accept(text)
        if (link == null || PairLink.isGift(link)) {
            mutableUi.update { it.copy(line = PairingWords.EDGE_NOT_LINK, lineIsError = true) }
            return
        }
        BridgeSupervisor.dropEdgeResult()
        runForPairing()
        if (bridge.value.running) sendEdge(link, bridge.value) else pendingEdge = link
        mutableUi.update { it.copy(link = "", line = null, lineIsError = false) }
    }

    fun enableConnector() {
        if (!BridgeSupervisor.enableConnector()) mutableUi.update { it.copy(line = PairingWords.CONNECTOR_NOT_SENT, lineIsError = true) }
    }

    fun armConnector() = connectorCommand(BridgeSupervisor.armConnector())
    fun disarmConnector() = connectorCommand(BridgeSupervisor.disarmConnector())
    fun revokeGrant(id: String) = connectorCommand(BridgeSupervisor.revokeGrant(id))
    fun resumeGrant(id: String) = connectorCommand(BridgeSupervisor.resumeGrant(id))

    private fun connectorCommand(sent: Boolean) {
        if (!sent) mutableUi.update { it.copy(line = PairingWords.CONNECTOR_NOT_SENT, lineIsError = true) }
    }

    fun disableConnector() {
        if (!BridgeSupervisor.turnConnectorOff()) mutableUi.update { it.copy(line = PairingWords.CONNECTOR_NOT_SENT, lineIsError = true) }
    }

    fun addEdge() {
        go(PairingScreen.Edge)
        mutableUi.update { it.copy(addingEdge = true) }
    }

    private fun sendEdge(link: String, b: BridgeState) {
        val also = mutableUi.value.addingEdge
        BridgeSupervisor.registerEdge(link, replace = !also && b.edgeInfo != null, also = also)
    }

    fun serveSite(domain: String, port: Int) {
        if (!BridgeSupervisor.serveSite(domain, port)) mutableUi.update { it.copy(line = PairingWords.CONNECTOR_NOT_SENT, lineIsError = true) }
    }

    fun stopSite() {
        if (!BridgeSupervisor.stopSite()) mutableUi.update { it.copy(line = PairingWords.CONNECTOR_NOT_SENT, lineIsError = true) }
    }

    fun forgetEdge() {
        if (!BridgeSupervisor.forgetEdge()) mutableUi.update { it.copy(line = PairingWords.EDGE_NOT_FORGOTTEN, lineIsError = true) }
    }

    /** Leaves whatever screen is open for the home screen, dropping a ticket or a join in progress. */
    fun finishConnection(pasted: String) {
        val entry = example.hq.spike.ui.webhost.WebHost.connectEntry(pasted)
        if (entry == null) mutableUi.update { it.copy(line = PairingWords.FINISH_BAD, lineIsError = true) }
        else mutableUi.update { it.copy(screen = PairingScreen.Approve, entry = entry, line = null, lineIsError = false) }
    }

    fun connectionApproved(callback: String) = mutableUi.update { it.copy(screen = PairingScreen.Return, callback = callback, entry = null) }

    fun home() {
        if (wantsTicket || bridge.value.join.inFlight()) BridgeSupervisor.cancelPairing()
        wantsTicket = false
        wantsShow = false
        wantsComputer = false
        ticketAsked = false
        pendingJoin = null
        pendingEdge = null
        BridgeSupervisor.forgetJoin()
        if (bridge.value.edge.inFlight) BridgeSupervisor.cancelPairing()
        BridgeSupervisor.dropEdgeResult()
        BridgeSupervisor.forgetTicketEnd()
        go(PairingScreen.Home)
        // The bridge was started only for this pairing unless the owner has it on.
        BridgeSupervisor.stopUnlessEnabled(getApplication())
        BridgeSupervisor.refreshPeers()
    }

    /**
     * The screen went out of sight: a join that was waiting for the bridge to start must not fire later, with
     * nobody looking, and a bridge that was started only for a pairing that is not live goes off again.
     */
    fun onHidden() {
        pendingJoin = null
        val b = bridge.value
        if (b.ticket == null && b.request == null && !b.join.inFlight() && !b.edge.inFlight) BridgeSupervisor.stopUnlessEnabled(getApplication())
    }

    /** Show the paired phone [peer]'s HQ on this phone: ask it for its sign-in and open the page that shows it. */
    fun showItsHq(peer: BridgePeer) {
        if (BridgeSupervisor.startFollowing(getApplication(), peer.id)) mutableUi.update { it.copy(screen = PairingScreen.Follow, line = null, lineIsError = false) }
    }

    /** Back to this phone's own HQ. */
    fun showOwnHq() {
        BridgeSupervisor.stopFollowing(getApplication())
        home()
    }

    fun askTakeOver(peer: BridgePeer?, planned: Boolean = false) {
        // A planned move asks the other phone to let go and takes its newest backup, so it needs the words.
        val live = if (peer == null || planned) null else Takeover.liveCopyAt(getApplication())
        mutableUi.update { if (it.takingOver) it else it.copy(takeOverAsk = peer, planned = planned, moveStep = null, takeOverError = null, liveCopyAtMs = live) }
        if (peer != null) lookForModelKey()
    }

    /** Off the main thread: the names come from the Keystore. */
    fun lookForModelKey() {
        viewModelScope.launch {
            val has = withContext(Dispatchers.IO) { KeyVault.hasModelKey(getApplication<Application>()) }
            mutableUi.update { it.copy(hasModelKey = has) }
        }
    }

    /** Moves HQ here from [peer] on purpose: it is asked to let go, then this phone becomes the HQ. */
    fun moveHere(words: String) {
        val peer = mutableUi.value.takeOverAsk ?: return
        if (mutableUi.value.takingOver) return
        mutableUi.update { it.copy(takingOver = true, moveStep = PairingWords.MOVE_START, takeOverError = null) }
        viewModelScope.launch {
            val outcome = Handover.move(getApplication(), peer.id, words) { step -> mutableUi.update { it.copy(moveStep = step) } }
            mutableUi.update {
                when (outcome) {
                    MoveOutcome.Done -> it.copy(takingOver = false, takeOverAsk = null, moveStep = null, screen = PairingScreen.Home, line = PairingWords.TAKEOVER_DONE, lineIsError = false)
                    is MoveOutcome.Failed -> it.takeOverFailed(outcome.reason, outcome.unchanged)
                }
            }
        }
    }

    /** Makes this phone the one that runs HQ, from the copy it holds. Words, when a backup needs them, are used once and dropped. */
    fun takeOver(words: String) {
        if (mutableUi.value.takingOver) return
        val live = mutableUi.value.liveCopyAtMs != null
        mutableUi.update { it.copy(takingOver = true, takeOverError = null) }
        viewModelScope.launch {
            val outcome = if (live) Takeover.runLive(getApplication()) else Takeover.run(getApplication(), words)
            mutableUi.update {
                when (outcome) {
                    TakeoverOutcome.Done -> it.copy(takingOver = false, takeOverAsk = null, screen = PairingScreen.Home, line = PairingWords.TAKEOVER_DONE, lineIsError = false)
                    is TakeoverOutcome.Failed -> it.takeOverFailed(outcome.reason, outcome.unchanged)
                }
            }
        }
    }

    /** Opens the page again for a phone already being shown. */
    fun openItsHq() = mutableUi.update { it.copy(screen = PairingScreen.Follow, line = null, lineIsError = false) }

    /** On the phone that holds HQ: let [peer] show it, or stop letting it. HQ restarts once, so the change takes hold. */
    fun letItShow(peer: BridgePeer, allow: Boolean) {
        val sent = BridgeSupervisor.allowFollower(peer.id, allow)
        if (!sent) mutableUi.update { it.copy(line = PairingWords.FOLLOW_NOT_SENT, lineIsError = true) }
    }

    /** Asks before a device may keep a copy: it can open the copy without the backup words. */
    fun askKeepCopy(peer: BridgePeer?) = mutableUi.update { it.copy(copyAsk = peer) }

    /** Let [peer] keep a live copy of this HQ, or stop letting it. */
    fun letItKeepCopy(peer: BridgePeer, allow: Boolean) {
        val sent = BridgeSupervisor.allowStandby(peer.id, allow)
        mutableUi.update {
            if (sent) it.copy(copyAsk = null) else it.copy(copyAsk = null, line = PairingWords.FOLLOW_NOT_SENT, lineIsError = true)
        }
    }

    /** Let [peer] ask how this phone is (battery, storage, memory, heat, network), or stop letting it. */
    fun letItSee(peer: BridgePeer, allow: Boolean) {
        val sent = BridgeSupervisor.allowFacts(peer.id, allow)
        if (!sent) mutableUi.update { it.copy(line = PairingWords.FOLLOW_NOT_SENT, lineIsError = true) }
    }

    /** Let [peer] ask which apps this phone has (recent or installed, by name), or stop letting it. Its own switch. */
    fun letItSeeApps(peer: BridgePeer, allow: Boolean) {
        val sent = BridgeSupervisor.allowApps(peer.id, allow)
        if (!sent) mutableUi.update { it.copy(line = PairingWords.FOLLOW_NOT_SENT, lineIsError = true) }
    }

    /** Let [peer] switch this phone's hotspot, or stop letting it. Its own switch: it changes something here. */
    fun letItSwitchHotspot(peer: BridgePeer, allow: Boolean) {
        val sent = BridgeSupervisor.allowHotspot(peer.id, allow)
        if (!sent) mutableUi.update { it.copy(line = PairingWords.FOLLOW_NOT_SENT, lineIsError = true) }
    }

    fun askRemove(peer: BridgePeer?) = mutableUi.update { it.copy(askRemove = peer, removeError = null) }

    fun confirmRemove() {
        val peer = mutableUi.value.askRemove ?: return
        val res = getApplication<Application>().resources
        val device = peer.name.ifBlank { "Unnamed device" }
        if (BridgeSupervisor.revoke(peer.id)) mutableUi.update { it.copy(askRemove = null, removeError = null, line = res.getString(R.string.remove_device_done, device), lineIsError = false) }
        else mutableUi.update { it.copy(removeError = res.getString(R.string.fail_remove_device_pairing_off, device)) }
    }

    fun refresh() {
        BridgeSupervisor.refreshPeers()
        BridgeSupervisor.refreshConnector()
        BridgeSupervisor.refreshSite()
    }

    internal fun dismissLine(source: NoticeSource? = null) {
        if (source == null || source == NoticeSource.Ui) mutableUi.update { it.copy(line = null, lineIsError = false) }
        if (source == null || source == NoticeSource.Bridge) BridgeSupervisor.dismissLine()
    }

    override fun onCleared() {
        if (wantsTicket || bridge.value.join.inFlight()) BridgeSupervisor.cancelPairing()
        BridgeSupervisor.stopUnlessEnabled(getApplication())
    }

    private companion object {
        val TAKES_A_CODE = setOf(PairingScreen.Scan, PairingScreen.Paste, PairingScreen.Confirm)
    }

    private fun JoinState.inFlight() = this is JoinState.Connecting || this is JoinState.ShowDigits
}
