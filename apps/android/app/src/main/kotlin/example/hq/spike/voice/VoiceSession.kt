package example.hq.spike.voice

import android.content.Context
import android.os.SystemClock
import android.util.Log
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import example.hq.spike.R
import example.hq.spike.data.ChatConnection
import example.hq.spike.data.ScreenShare
import example.hq.spike.data.StoredMessage
import kotlinx.coroutines.delay
import example.hq.spike.data.HqServices
import example.hq.spike.data.Connection
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withTimeoutOrNull
import example.hq.spike.download.DlState
import example.hq.spike.download.Downloads
import example.hq.spike.download.LargeDownload
import example.hq.spike.ui.shell.Words
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/** What a Share tap would send: from which app (blank when Android would not say) and how many characters. */
data class TextOffer(val app: String, val chars: Int)

enum class VoicePhase { NeedsModel, Downloading, ModelReady, Preparing, Listening, Checking, Thinking, LookingUp, Answering, Idle, MicNeeded, MicBlocked, Stopped, WaitingForHq }

data class VoiceState(
    val phase: VoicePhase = VoicePhase.Idle,
    val heard: String = "",
    val reply: String = "",
    val problem: String? = null,
    /** The silent tries in a row, so a second one can say more than the first. */
    val silent: Int = 0,
    /** The chat this question landed in, so the sheet can open it. */
    val threadId: String? = null,
    /** The turn ended waiting for the owner's OK; the sheet says so instead of showing an error. */
    val needsOk: Boolean = false,
    /** The recogniser is still loading while the microphone listens: [Cold] until it shows words. */
    val cold: Boolean = false,
    /** Loading took longer than 2.5 s, so the label falls back to Getting ready. */
    val slowLoad: Boolean = false,
    /** The socket to HQ dropped while HQ itself is still working. */
    val reconnecting: Boolean = false,
    /** An answer came after the sheet closed and no notice was posted. */
    val afterClose: Boolean = false,
    /** The chip: what the app under the sheet is showing, which the question will mention. Null when nothing is attached. */
    val screen: String? = null,
    /** Android did not offer the screen to this press; the sheet says how to turn that on (a few times only). */
    val screenHint: Boolean = false,
    /** The question is waiting in the chat because HQ was busy with something else; it goes by itself when HQ is free. */
    val queued: Boolean = false,
    /** The screen's words this press read and the owner may share; null when there are none to offer. */
    val textOffer: TextOffer? = null,
    /** The owner tapped Share: the text goes with the next question only. */
    val textShared: Boolean = false,
    /** The screen (its words or its picture) did not go with this question: it had to wait in the chat, or the picture could not be sent. */
    val textLeftOut: Boolean = false,
    /** The screen's words look like a mobile-money message, so they are not offered or attached to a question. */
    val moneyTextLeftOut: Boolean = false,
    /** The chip for the picture of the screen that goes with the question: the app's name. Null when no picture is attached. */
    val picture: String? = null,
    /** HQ needs more than a quick look, so the sheet hands the owner to the chat by itself instead of asking them to close it and open it. */
    val handover: Boolean = false,
    /** The words in the box: what was heard, typed, or both, while they wait to be sent. Empty once they are sent. */
    val draft: String = "",
    /** Where the cursor goes when the box is filled from outside (dictation, Undo, a restore). */
    val cursor: Int = 0,
    /** Goes up each time the session itself changes [draft], so the box takes the new words; typing never moves it. */
    val rev: Int = 0,
    /** The last words dictated can be taken back. */
    val canUndo: Boolean = false,
    /** The words were left unsent last time and have come back; the sheet says so until the next edit. */
    val restored: Boolean = false,
)

/** What listens: the phone's own recogniser in the app, a script in tests. [onRecording] fires when the microphone is really open. */
fun interface Hearer {
    suspend fun hear(stop: AtomicBoolean, onRecording: () -> Unit, onPartial: (String) -> Unit, onLoad: (Ears.Load) -> Unit): String
}

/**
 * One open voice sheet: hear, ask, show the answer as it arrives, then wait for the next tap. A tap while HQ is
 * answering interrupts it and listens again. Follow-up questions stay in the same chat thread.
 */
class VoiceSession(
    private val app: Context,
    private val scope: CoroutineScope,
    private val connection: ChatConnection,
    private val status: StateFlow<Connection> = HqServices.get(app).status,
    private val handoff: VoiceHandoff = VoiceHandoff.get(app),
    /** The main chat's id, or null from an HQ that has none or does not answer: the question then starts its own chat as before. */
    private val mainChat: suspend () -> String? = { MainChat.lookup(app, HqServices.get(app).client) },
    private val pause: MediaPause = MediaPause(app.getSystemService(android.media.AudioManager::class.java)),
    private val now: () -> Long = System::currentTimeMillis,
    /** Where a question waits when the main chat is busy or HQ is not up: the same outbox the chat screen uses, sent by the process. */
    private val outbox: example.hq.spike.data.ChatOutbox = HqServices.get(app).chatOutbox,
    private val pump: () -> Unit = { HqServices.get(app).chatSender.pump() },
    /** Does a note, a task or a reminder with no model, for when HQ cannot answer ([LocalVerbs]). */
    private val local: suspend (LocalVerb) -> LocalOutcome = { LocalVerbRunner(app, HqServices.get(app).client, example.hq.spike.capture.Outbox.of(app)).run(it) },
    /** The words not yet sent, kept across a closed sheet. */
    private val drafts: VoiceDraft = VoiceDraft.of(app, scope),
    /** Patient: a pause to think does not end the request, because the words wait on the sheet to be checked and sent. */
    private val hearer: Hearer = Hearer { stop, rec, part, load -> VoiceEngines.ears(app).hear(stop, patient = true, onRecording = rec, onPartial = part, onLoad = load) },
    private val modelReady: () -> Boolean = { VoiceModels(app).ready() },
) {
    private val models = VoiceModels(app)
    private val words = Words.of(app)
    private val client = HqServices.get(app).client
    private val turn = VoiceTurn(
        connection.events, connection.connected, { content, thread, clientId, screen -> connection.sendChat(content, thread, clientId, source = StoredMessage.SPOKEN, screen = screen) },
        resume = { connection.resume(it) },
        lastReply = { id -> runCatching { client.messages(id).lastOrNull { it.role != "user" }?.content }.getOrNull() },
        stillRunning = { id -> runCatching { id in client.threads().running }.getOrDefault(false) },
    )
    private val _state = MutableStateFlow(VoiceState())
    val state: StateFlow<VoiceState> = _state

    /** The box's selection, as the owner last left it: dictation goes at its start, over it when a stretch is selected. */
    private var selStart = 0
    private var selEnd = 0
    /** The pieces dictated into this box, for Undo. */
    private val dictated = DictationLog()

    private var threadId: String? = null
    /** The chat the questions of this sheet go to once it is known; found once, on the first question. */
    private var target: String? = null
    private var targetAsked = false
    /** The screen that was last seen, and whether the owner took its chip off for this press. */
    private var seen: ScreenContext? = null
    private var dropped = false
    /** The owner tapped Share for the next question; cleared when that question goes. */
    private var sharing = false
    private var seenText: ScreenText? = null
    /** The picture of the screen that was last seen, and whether the owner took its chip off. */
    private var seenPicture: ScreenPicture? = null
    private var pictureDropped = false
    /** The picture was left behind: it could not be sent, or the question had to wait where nothing is uploaded. */
    private var pictureHeld = false
    /** The owner is in the chat now (the sheet opened it), so no notice is needed when the answer comes. */
    private var inChat = false
    /** The page's words that went with the question in flight, so a question that must wait can say they did not. */
    private var shared: ScreenText? = null
    /** HQ refused the question because the chat already has a reply running: it is queued, not lost. */
    private var busyRefused = false
    private var sentAt = 0L
    private var clientId = VoiceTurn.newClientId()
    private var worked = false
    private var job: Job? = null
    /** This sheet's own stop switch for the request it is hearing; dictation for other apps has its own. */
    @Volatile private var hearing = AtomicBoolean(true)

    init {
        // Phase changes with a monotonic clock, for latency runs from adb. Never the words: logcat is not private enough.
        scope.launch {
            _state.map { it.phase }.distinctUntilChanged().collect { Log.i(TAG, "phase=$it at=${SystemClock.elapsedRealtime()}") }
        }
        scope.launch { connection.connected.collect { up -> _state.update { it.copy(reconnecting = !up) } } }
        scope.launch(Dispatchers.IO) { handoff.unseenAnswer()?.let { _state.update { s -> s.copy(afterClose = true) } } }
        scope.launch(Dispatchers.IO) { models.dropRetired() }
        scope.launch { Downloads.states.map { it[VoiceModels.ITEM_ID] }.distinctUntilChanged().collect(::onDownload) }
    }

    /** The model's job on the shared download engine, made on first use so the sheet's row has something to act on. */
    fun engine(): LargeDownload = Downloads.engine(app, models.item())

    private fun waitingPhase(s: DlState?) = when (s) {
        DlState.WaitingWifi, is DlState.Downloading, is DlState.PausedWifi, is DlState.PausedOwner, is DlState.CutOff, DlState.Checking -> VoicePhase.Downloading
        else -> VoicePhase.NeedsModel
    }

    /** Follows the download while the sheet shows the model's row. When the model lands it says so and waits: nothing listens by itself. */
    private fun onDownload(s: DlState?) {
        val phase = _state.value.phase
        if (phase != VoicePhase.NeedsModel && phase != VoicePhase.Downloading) return
        if (s is DlState.Done) {
            scope.launch(Dispatchers.IO) {
                if (models.finish()) _state.update { VoiceState(VoicePhase.ModelReady) }
                else _state.update { it.copy(phase = VoicePhase.NeedsModel, problem = words.s(R.string.speech_unpack_failed)) }
            }
        } else {
            _state.update { it.copy(phase = waitingPhase(s)) }
        }
    }

    fun micPressed() = when (_state.value.phase) {
        VoicePhase.NeedsModel, VoicePhase.Downloading, VoicePhase.Preparing -> Unit
        VoicePhase.MicNeeded, VoicePhase.MicBlocked -> listen()
        VoicePhase.Listening -> hearing.set(true)
        VoicePhase.ModelReady -> listen()
        // Say more: the microphone opens and what is heard goes into the box at the cursor; nothing already there is dropped.
        VoicePhase.Checking -> listen()
        VoicePhase.Thinking, VoicePhase.LookingUp, VoicePhase.Answering -> stop()
        VoicePhase.Stopped -> listen()
        VoicePhase.Idle -> listen()
        VoicePhase.WaitingForHq -> Unit
    }

    /** Don't send: the question is dropped and its words go back in the box, to fix or send, as nothing was sent. */
    fun dontSend() {
        job?.cancel()
        _state.update { it.copy(phase = VoicePhase.Idle, problem = null) }
        val back = _state.value.heard
        if (back.isNotBlank()) fill(back, back.length, VoicePhase.Checking)
    }

    /** Puts [text] in the box from outside: the box takes it (the revision moves), the cursor goes to [cursor], and Undo starts afresh. */
    private fun fill(text: String, cursor: Int, phase: VoicePhase? = null, restored: Boolean = false) {
        selStart = cursor
        selEnd = cursor
        dictated.clear()
        _state.update { it.copy(phase = phase ?: it.phase, draft = text, cursor = cursor, rev = it.rev + 1, canUndo = false, restored = restored) }
        // A restore is not a change: the saved copy keeps its own date, so old words still go stale.
        if (!restored) drafts.save(text)
    }

    /** The owner typed, deleted or moved the cursor in the box. A change of words is kept for later; a move only remembers where dictation goes. */
    fun edit(text: String, start: Int, end: Int) {
        selStart = minOf(start, end).coerceIn(0, text.length)
        selEnd = maxOf(start, end).coerceIn(selStart, text.length)
        if (text == _state.value.draft) return
        dictated.matches(text)
        _state.update { it.copy(draft = text, canUndo = dictated.canUndo, restored = false) }
        drafts.save(text)
    }

    /** Takes back the last words dictated, leaving the box as it was before them, if the box has not been changed since. */
    fun undo() {
        val piece = dictated.undo(_state.value.draft)
        if (piece == null) return _state.update { it.copy(canUndo = false) }
        selStart = piece.baseCursor
        selEnd = piece.baseCursor
        _state.update { it.copy(draft = piece.base, cursor = piece.baseCursor, rev = it.rev + 1, canUndo = dictated.canUndo, problem = null, restored = false) }
        drafts.save(piece.base)
    }

    /** Throws the words away and listens afresh: what Say again used to do. */
    fun startOver() {
        job?.cancel()
        hearing.set(true)
        dictated.clear()
        selStart = 0
        selEnd = 0
        drafts.clear()
        _state.update { it.copy(draft = "", cursor = 0, rev = it.rev + 1, canUndo = false, restored = false, problem = null) }
        listen()
    }

    /**
     * The sheet opened with words left from before: they come back in the box and nothing listens over them, so the owner
     * chooses to carry on, send or start over. False when there is nothing to bring back (or something is already on the sheet).
     */
    fun restore(): Boolean {
        val now = _state.value
        if (now.phase != VoicePhase.Idle || now.draft.isNotBlank()) return false
        val back = drafts.load() ?: return false
        fill(back, back.length, VoicePhase.Checking, restored = true)
        return true
    }

    /** Send again: the words that were heard go out once more, as a new request. */
    fun sendAgain() {
        val words = _state.value.heard.takeIf { it.isNotBlank() } ?: return
        run { ask(words) }
    }

    /** The owner opened the chat: the next-open line has done its job, and the chat shows the answer itself. */
    fun chatOpened() {
        inChat = true
        handoff.markSeen()
    }

    /** Stop only stops: HQ is told, nothing listens, and the next tap asks again. */
    private fun stop() {
        interrupt()
        _state.update { it.copy(phase = VoicePhase.Stopped) }
    }

    fun listen() = run { hearThenAsk() }

    /** Every piece of work the sheet starts goes through here: one at a time, and a failure is shown, never a crash. */
    private fun run(work: suspend () -> Unit) {
        job?.cancel()
        job = scope.launch {
            try {
                work()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Ears.Busy) {
                refuse(words.s(R.string.voice_mic_busy))
            } catch (e: Exception) {
                Log.w(TAG, "voice turn failed", e)
                refuse(words.s(R.string.voice_engine_failed))
            }
        }
    }

    /** Android's dialog answered "Don't allow" once: the button becomes Allow and Type instead is offered. */
    fun micNeeded() {
        _state.update { it.copy(phase = VoicePhase.MicNeeded, problem = null) }
        syncOffer()
    }

    /** Android will not ask again: the sheet says so and points at App info. [still] adds the line for a return with the microphone still off. */
    fun micBlocked(still: Boolean = false) {
        _state.update { it.copy(phase = VoicePhase.MicBlocked, problem = if (still) words.s(R.string.voice_mic_still_off) else null) }
        syncOffer()
    }

    /** Words already in the box stay there for another go (the phase is Checking, not a bare Idle). */
    fun refuse(problem: String) = _state.update { it.copy(phase = if (it.draft.isBlank()) VoicePhase.Idle else VoicePhase.Checking, problem = problem) }

    /** The sheet left the screen: stop hearing, and stop HQ's answer if one is running. */
    fun quiet() {
        pause.release()
        // Words on the sheet, including a half-heard piece, wait for the next time it opens.
        _state.value.draft.takeIf { it.isNotBlank() }?.let(drafts::save)
        drafts.flush()
        // The page's words and its picture were only ever held for this sheet.
        ScreenContexts.clearText()
        ScreenContexts.clearPicture()
        sharing = false
        val phase = _state.value.phase
        // Closing keeps HQ working unless the question just went out and no tool has started: then it was a slip.
        val slip = !worked && SystemClock.elapsedRealtime() - sentAt < SLIP_MS
        val working = phase == VoicePhase.Thinking || phase == VoicePhase.LookingUp || phase == VoicePhase.Answering
        if (phase != VoicePhase.Idle) { if (slip) interrupt() else { job?.cancel(); hearing.set(true) } }
        // HQ keeps working: one watcher takes the question over and says so once, quietly, when it ends.
        if (working && !slip && !inChat) handoff.adopt(Pending(clientId, threadId, System.currentTimeMillis()))
        _state.update { it.copy(phase = VoicePhase.Idle) }
    }

    /** The recogniser stays loaded for the next request (see [VoiceEngines]); only this sheet's work stops. */
    fun close() {
        pause.release()
        job?.cancel()
        hearing.set(true)
        drafts.flush()
    }

    /** What this press showed, unless the owner took the chip off. A new press brings a new context, which puts the chip back. */
    private fun screenNow(): ScreenContext? {
        val latest = ScreenContexts.latest(now())
        if (latest !== seen) {
            seen = latest
            dropped = false
        }
        return if (dropped) null else latest
    }

    /** The chip's x: this question and the ones after it in this sheet leave the address out. */
    fun dropScreen() {
        dropped = true
        _state.update { it.copy(screen = null) }
    }

    /** The picture of this press, unless the owner took its chip off or the screen's words look like a money message. */
    private fun pictureNow(): ScreenPicture? {
        val latest = ScreenContexts.latestPicture(now())
        if (latest !== seenPicture) {
            seenPicture = latest
            pictureDropped = false
        }
        return if (pictureDropped || moneyScreenNow()) null else latest
    }

    /** The chip's x: the picture stays on the phone for this question and the ones after it in this sheet. */
    fun dropPicture() {
        pictureDropped = true
        _state.update { it.copy(picture = null) }
    }

    /** The words on screen that this press read, when this app may be read and they are still fresh. */
    private fun textNow(): ScreenText? = ScreenContexts.latestText(now())

    /** True when the screen's words look like a mobile-money message, whether or not the owner chose to share them. */
    private fun moneyScreenNow(): Boolean = textNow()?.let { ScreenTextRules.moneyMessage(it.share.text) } == true

    /** The owner tapped Share: the next question carries the screen's words, and the sheet says how many. Money messages stay out. */
    fun shareText() {
        val latest = textNow() ?: return
        if (ScreenTextRules.moneyMessage(latest.share.text)) {
            _state.update { it.copy(textOffer = null, textShared = false, moneyTextLeftOut = true, picture = null) }
            return
        }
        sharing = true
        _state.update { it.copy(textShared = true) }
    }

    /** The chip's x on the shared words: they stay on the phone. */
    fun dropText() {
        sharing = false
        _state.update { it.copy(textShared = false) }
    }

    /** A new press brings a new screen, so its offer replaces the last one and a Share tap from before does not carry over. */
    private fun syncOffer() {
        val latest = textNow()
        val money = latest != null && ScreenTextRules.moneyMessage(latest.share.text)
        if (latest !== seenText) {
            seenText = latest
            sharing = false
        }
        _state.update {
            it.copy(
                textOffer = if (money) null else latest?.let { t -> TextOffer(t.share.app, t.chars) },
                textShared = sharing && latest != null && !money,
                moneyTextLeftOut = money,
                picture = pictureNow()?.app,
            )
        }
    }

    private suspend fun hearThenAsk() {
        if (!modelReady()) {
            _state.update { VoiceState(waitingPhase(engine().state.value), draft = it.draft, cursor = it.cursor, rev = it.rev) }
            return
        }
        if (MicAsk.onCall(app.getSystemService(android.media.AudioManager::class.java)?.mode ?: 0)) return refuse(words.s(R.string.voice_on_call))
        // The video behind the sheet pauses, so the microphone hears the owner and not it. It plays again when the sheet closes.
        pause.hold()
        // Words already in the box stay: what is heard goes in at the cursor, over a selected stretch if there is one.
        val box = _state.value.draft
        val more = box.isNotBlank()
        val from = if (more) selStart.coerceIn(0, box.length) else 0
        val to = if (more) selEnd.coerceIn(from, box.length) else box.length
        val head = box.removeRange(from, to)
        val hint = ScreenContexts.systemOff && ScreenHint.due(app).also { due -> if (due) ScreenHint.markShown(app) }
        _state.update { VoiceState(VoicePhase.Preparing, silent = it.silent, threadId = it.threadId, screen = screenNow()?.chip(), screenHint = hint, picture = pictureNow()?.app, draft = box, cursor = from, rev = it.rev + 1, canUndo = false) }
        syncOffer()
        _state.update { it.copy(heard = "", problem = null, needsOk = false, cold = false, slowLoad = false) }
        val stop = AtomicBoolean(false).also { hearing = it }
        val said = hearer.hear(
            stop,
            onRecording = { _state.update { it.copy(phase = VoicePhase.Listening) } },
            // The live words show in the box where they will land; each partial replaces the last, never adds to it.
            onPartial = { partial ->
                val live = Dictation.splice(head, from, partial)
                _state.update { it.copy(draft = live.text, cursor = live.cursor, rev = it.rev + 1, cold = false, slowLoad = false) }
            },
            onLoad = { load -> _state.update { it.copy(cold = load != Ears.Load.Ready, slowLoad = load == Ears.Load.Slow) } },
        ).trim()
        _state.update { it.copy(cold = false, slowLoad = false) }
        if (said.isEmpty()) {
            if (more) {
                // Nothing new was heard: the words that were there stay exactly as they were, and one tap tries again.
                selStart = to
                selEnd = to
                _state.update { it.copy(phase = VoicePhase.Checking, draft = box, cursor = to, rev = it.rev + 1, canUndo = dictated.canUndo, problem = words.s(R.string.voice_nothing_heard)) }
                return
            }
            val silent = _state.value.silent + 1
            _state.update { it.copy(silent = silent, draft = "", cursor = 0, rev = it.rev + 1) }
            return refuse(MicAsk.silenceLine(silent, android.os.Build.VERSION.SDK_INT).let { VoiceWords.silence(words, it) })
        }
        // The words wait on the sheet: the owner reads them, fixes a misheard name if need be, adds more, and sends.
        val heard = if (more) said else Invocation.strip(said)
        val joined = Dictation.splice(head, from, heard)
        selStart = joined.cursor
        selEnd = joined.cursor
        if (more) dictated.add(Spliced(joined.text, joined.cursor, box, to)) else dictated.clear()
        _state.update { it.copy(silent = 0, phase = VoicePhase.Checking, draft = joined.text, cursor = joined.cursor, rev = it.rev + 1, canUndo = dictated.canUndo, restored = false) }
        drafts.save(joined.text)
    }

    /** Sends the words on the sheet, as heard and maybe corrected, or typed with no microphone at all. */
    fun send(text: String) {
        val question = text.trim()
        if (question.isEmpty()) return
        // The words stay saved until HQ has taken them, so a question that never got through is not lost with the sheet.
        drafts.save(question)
        dictated.clear()
        _state.update { it.copy(heard = question, draft = "", cursor = 0, rev = it.rev + 1, canUndo = false, restored = false, problem = null) }
        run { ask(question) }
    }

    /** HQ must be up before a question goes: wait for it while it starts, say so at once if it has stopped. */
    private suspend fun ask(question: String) {
        // The screen's words go with this one question if the owner tapped Share, and are not offered as shared again.
        val offered = if (sharing) textNow() else null
        sharing = false
        val moneyText = offered != null && ScreenTextRules.moneyMessage(offered.share.text)
        val text = offered.takeUnless { moneyText }
        shared = text
        val screenMoney = moneyText || moneyScreenNow()
        // A note, task or reminder said in plain words needs no picture; anything else is asked with it, unless the owner took it off.
        val shot = if (!screenMoney && LocalVerbs.parse(question, java.time.LocalDateTime.now()) == null) pictureNow() else null
        pictureHeld = shot != null
        inChat = false
        _state.update { it.copy(heard = question, reply = "", problem = null, needsOk = false, queued = false, textShared = false, textLeftOut = false, moneyTextLeftOut = screenMoney, picture = if (screenMoney) null else it.picture, handover = false) }
        if (!connection.connected.value) {
            if (status.value is Connection.Stopped) return refuse(words.s(R.string.voice_fail_hq_stopped))
            _state.update { it.copy(phase = VoicePhase.WaitingForHq) }
            // HQ did not come up in time: the question waits in the chat and goes when it does, instead of being lost.
            val up = withTimeoutOrNull(WAIT_FOR_HQ_MS) { connection.connected.first { it } }
            if (up == null) {
                // A note, task or reminder needs no model: do it now rather than let it wait for a connection.
                if (doLocally(question)) return
                return waitInChat(question) { refuse(words.s(R.string.voice_fail_no_reply)) }
            }
        }
        _state.update { it.copy(phase = VoicePhase.Thinking) }
        sentAt = SystemClock.elapsedRealtime()
        worked = false
        clientId = VoiceTurn.newClientId()
        val destination = threadId ?: chatTarget()
        busyRefused = false
        val picture = shot?.let { upload(it) }
        if (shot != null && picture == null) _state.update { it.copy(textLeftOut = true) }
        if (picture != null) pictureHeld = false
        val share = if (text == null && picture == null) null else ScreenShare(text?.share?.app ?: shot?.app.orEmpty(), text?.share?.text.orEmpty(), picture)
        // A lookup that has not started to answer after a few seconds is real work: the chat shows it, so the sheet opens it.
        val patience = scope.launch {
            delay(THINK_HANDOVER_MS)
            _state.update { if (it.phase == VoicePhase.Thinking && it.reply.isBlank()) it.copy(handover = true) else it }
        }
        try {
            turn.ask(ScreenContextRules.withReference(question, screenNow(), text?.share?.app, textWithheld = moneyText), destination, clientId, share).collect(::onOutput)
        } finally {
            patience.cancel()
        }
        if (busyRefused) {
            busyRefused = false
            return waitInChat(question) { _state.update { it.copy(phase = VoicePhase.Idle) } }
        }
        // HQ could not answer and had done nothing: a plain note, task or reminder is still done, and the sheet says so.
        val ended = _state.value
        if (ended.problem != null && !worked && ended.reply.isBlank() && !ended.needsOk && ended.phase != VoicePhase.Stopped && doLocally(question)) return
        _state.update { if (it.phase == VoicePhase.Stopped) it else it.copy(phase = VoicePhase.Idle) }
    }

    /** The picture as an upload to HQ, or null when it could not go in time (the question then goes without it, and the sheet says so). */
    private suspend fun upload(p: ScreenPicture): example.hq.spike.ui.chat.blocks.Attachment? = try {
        withTimeoutOrNull(UPLOAD_WAIT_MS) {
            client.uploadFile("screen-${p.at}.jpg", "image/jpeg", p.jpeg.size.toLong(), ScreenPictureRules.MAX_BYTES.toLong()) { java.io.ByteArrayInputStream(p.jpeg) }
        }
    } catch (e: CancellationException) {
        throw e
    } catch (e: Exception) {
        Log.w(TAG, "screen picture not sent", e)
        null
    }

    /** True when the question was one of the three local verbs and was done (or is kept on the phone); false leaves HQ's own failure as it was. */
    private suspend fun doLocally(question: String): Boolean {
        val zone = java.time.ZoneId.systemDefault()
        val at = java.time.Instant.ofEpochMilli(now())
        val verb = LocalVerbs.parse(question, at.atZone(zone).toLocalDateTime()) ?: return false
        val outcome = local(verb)
        if (outcome == LocalOutcome.Failed) return false
        val line = localLine(verb, outcome == LocalOutcome.Kept, at, zone)
        drafts.clear()
        _state.update { it.copy(phase = VoicePhase.Idle, problem = null, reply = line, needsOk = false, queued = false) }
        return true
    }

    private fun localLine(verb: LocalVerb, kept: Boolean, now: java.time.Instant, zone: java.time.ZoneId): String = when (verb) {
        is LocalVerb.Note -> words.s(if (kept) R.string.voice_local_note_kept else R.string.voice_local_note, verb.text)
        is LocalVerb.Task -> words.s(if (kept) R.string.voice_local_task_kept else R.string.voice_local_task, verb.title)
        is LocalVerb.Remind -> {
            val due = verb.at.atZone(zone).toInstant()
            val time = words.clock(due, zone)
            if (verb.at.toLocalDate() == now.atZone(zone).toLocalDate()) words.s(R.string.voice_local_reminder_today, time, verb.title)
            else words.s(R.string.voice_local_reminder_later, words.clockOrDay(due, now, zone), time, verb.title)
        }
    }

    /** Puts the question in the chat's outbox, where the process sends it as soon as the chat is free. [full] runs when the outbox has no room. */
    private suspend fun waitInChat(question: String, full: () -> Unit) {
        val where = threadId ?: chatTarget()
        if (!queueForLater(question, where)) return full()
    }

    /** True when the question was saved to wait; the sheet then says so instead of showing HQ's refusal. */
    internal fun queueForLater(question: String, where: String?): Boolean {
        val text = ScreenContextRules.withReference(question, screenNow())
        val entry = example.hq.spike.data.ChatOutbox.Entry(VoiceTurn.newClientId(), where, text, text, emptyList(), now(), source = StoredMessage.SPOKEN)
        if (outbox.add(entry) != example.hq.spike.data.ChatOutbox.Added.Ok) return false
        drafts.clear()
        // The outbox is a file on the phone, and the screen's words are never written to it: they were left behind.
        _state.update { it.copy(phase = VoicePhase.Idle, problem = null, queued = true, threadId = where ?: it.threadId, textLeftOut = shared != null || pictureHeld) }
        shared = null
        pump()
        return true
    }

    /** The main chat, asked for once per sheet. A question that is refused or answered there is still this sheet's own turn: [threadId] is set only from HQ's word. */
    private suspend fun chatTarget(): String? {
        if (!targetAsked) {
            targetAsked = true
            target = withTimeoutOrNull(MAIN_LOOKUP_MS) { mainChat() }
        }
        return target
    }

    internal fun onOutput(out: TurnOutput) {
        when (out) {
            is TurnOutput.Thread -> { drafts.clear(); threadId = out.id; if (out.id != target) example.hq.spike.ui.chat.SpokenThreads.mark(app, out.id); _state.update { it.copy(threadId = out.id) } }
            is TurnOutput.Text -> _state.update { it.copy(phase = VoicePhase.Answering, reply = it.reply + out.chunk) }
            is TurnOutput.Failed -> {
                if (out.reason == VoiceTurn.BUSY) busyRefused = true
                _state.update { it.copy(problem = lineFor(out.reason)) }
            }
            TurnOutput.NeedsOk -> _state.update { it.copy(needsOk = true) }
            is TurnOutput.Reset -> _state.update { it.copy(reply = out.text) }
            TurnOutput.Working -> { worked = true; _state.update { it.copy(phase = VoicePhase.LookingUp, handover = true) } }
            TurnOutput.Done -> example.hq.spike.ui.chat.LaterAsksPrefs.markVoiceTurnDone(app)
        }
    }

    /** The turn's own failure sentences are catalogue words; anything else is HQ's own reason, shown as it came. */
    private fun lineFor(reason: String) = when (reason) {
        VoiceTurn.HQ_STOPPED -> words.s(R.string.voice_fail_hq_stopped)
        VoiceTurn.RESTARTING -> words.s(R.string.voice_fail_restarting)
        VoiceTurn.NO_REPLY -> words.s(R.string.voice_fail_no_reply)
        VoiceTurn.STILL_WORKING -> words.s(R.string.voice_still_working)
        VoiceTurn.LOST_PART -> words.s(R.string.voice_fail_lost_part)
        VoiceTurn.BUSY -> words.s(R.string.voice_fail_busy)
        VoiceTurn.NOT_ACCEPTED -> words.s(R.string.voice_fail_not_accepted)
        else -> reason
    }

    private fun interrupt() {
        job?.cancel()
        hearing.set(true)
        val phase = _state.value.phase
        if (phase == VoicePhase.Thinking || phase == VoicePhase.LookingUp || phase == VoicePhase.Answering) threadId?.let(connection::stop)
    }

    private companion object {
        const val TAG = "HqVoice"
        const val SLIP_MS = 3_000L
        const val WAIT_FOR_HQ_MS = 30_000L
        const val MAIN_LOOKUP_MS = 2_000L
        const val UPLOAD_WAIT_MS = 15_000L
        /** Quick answers start streaming well inside this; a silent thinking turn this long is work for the chat. */
        const val THINK_HANDOVER_MS = 6_000L
    }
}
