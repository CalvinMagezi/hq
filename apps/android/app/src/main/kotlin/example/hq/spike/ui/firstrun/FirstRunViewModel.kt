package example.hq.spike.ui.firstrun

import android.app.Application
import android.net.Uri
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import example.hq.spike.HubService
import example.hq.spike.KeyVault
import example.hq.spike.R
import example.hq.spike.bridge.BridgeSupervisor
import example.hq.spike.bridge.GiftFailure
import example.hq.spike.bridge.GiftState
import example.hq.spike.bridge.JoinState
import example.hq.spike.data.HqServices
import example.hq.spike.ui.pairing.PairLink
import java.io.File
import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** What the first-run screens show. Credentials typed here live in memory until Next seals them, and are never saved to a file. */
data class FirstRunUi(
    val step: Step? = null,
    val provider: Provider = Provider.OpenRouter,
    val key: String = "",
    val showKey: Boolean = false,
    val baseUrl: String = "",
    val modelName: String = "",
    val error: String? = null,
    val checking: Boolean = false,
    val checkResult: String? = null,
    val busy: Boolean = false,
    val backup: Uri? = null,
    val backupName: String? = null,
    val secretKind: SecretKind = SecretKind.Words,
    val words: String = "",
    val passphrase: String = "",
    val keyFile: Uri? = null,
    val keyFileName: String? = null,
    val restoring: Boolean = false,
    val restored: Boolean = false,
    val moved: Boolean = false,
    val movedFacts: MovedFacts? = null,
    val movedChecking: Boolean = false,
    val movedForgot: Boolean = false,
    val confirmFresh: Boolean = false,
    val gift: GiftUi = GiftUi(),
    val join: JoinUi = JoinUi(),
    /** This phone was added to another phone's HQ and the person opened it: the shell goes there, then clears this. */
    val openHub: Boolean = false,
    /** A line at the top of the model step, such as why a restored phone still needs an AI sign-in. */
    val notice: String? = null,
)

/** Whether the AI sign-in on the screen is still the one [other] held. */
internal fun FirstRunUi.sameKeyAs(other: FirstRunUi): Boolean = provider == other.provider && key == other.key && baseUrl == other.baseUrl

class FirstRunViewModel(app: Application, initial: Step?) : AndroidViewModel(app) {
    private val store = FirstRunStore(app)
    private val mutableUi = MutableStateFlow(FirstRunUi(step = initial))
    val ui: StateFlow<FirstRunUi> = mutableUi.asStateFlow()

    /** A gift code taken while the bridge was still starting; sent as soon as it is up. */
    private var pendingGift: String? = null
    private var waitingJob: Job? = null
    /** A join code taken while the bridge was still starting; sent as soon as it is up. */
    private var pendingJoin: String? = null
    private var joinWaitJob: Job? = null

    init {
        Restore.clearStale(app)
        // The bridge's report of a gift in progress joins the screen's state. It never holds the key.
        viewModelScope.launch {
            BridgeSupervisor.state.collect { b ->
                mutableUi.update { it.copy(gift = it.gift.copy(state = b.gift, waiting = it.gift.waiting && b.gift == GiftState.Idle)) }
                val link = pendingGift
                if (b.running && link != null) {
                    pendingGift = null
                    waitingJob?.cancel()
                    BridgeSupervisor.receiveGift(link)
                }
                mutableUi.update { it.copy(join = it.join.copy(join = b.join, follow = b.follow, relay = b.relay, waiting = it.join.waiting && b.join == JoinState.Idle)) }
                val joinLink = pendingJoin
                if (b.running && joinLink != null) {
                    pendingJoin = null
                    joinWaitJob?.cancel()
                    BridgeSupervisor.join(joinLink)
                }
            }
        }
        // Closed after this phone paired and before its HQ opened: the follow target is set, so the screen picks up where it was.
        if (initial == Step.Join && BridgeSupervisor.followTarget(app) != null) mutableUi.update { it.copy(join = it.join.copy(resumed = true)) }
        if (store.moved()) {
            mutableUi.update { it.copy(moved = true) }
            if (initial != null && initial != Step.Welcome && initial != Step.Restore) prepareMoved(notesOnly = false)
        }
    }

    val actions = FirstRunActions(
        onNewHq = { go(Step.Model) },
        onRestore = { go(Step.Restore) },
        onBack = ::back,
        onProvider = { p -> mutableUi.update { it.copy(provider = p, error = null, checkResult = null) } },
        onKey = { v -> mutableUi.update { it.copy(key = v, error = null, checkResult = null) } },
        onShowKey = { mutableUi.update { it.copy(showKey = !it.showKey) } },
        onBaseUrl = { v -> mutableUi.update { it.copy(baseUrl = v, error = null, checkResult = null) } },
        onModelName = { v -> mutableUi.update { it.copy(modelName = v, error = null) } },
        onCheck = ::check,
        onModelNext = ::modelNext,
        onStart = ::start,
        onBackup = { uri, name -> mutableUi.update { it.copy(backup = uri, backupName = name, error = null) } },
        onSecretKind = { k -> mutableUi.update { it.copy(secretKind = k, error = null) } },
        onWords = { v -> mutableUi.update { it.copy(words = v, error = null) } },
        onPassphrase = { v -> mutableUi.update { it.copy(passphrase = v, error = null) } },
        onKeyFile = { uri, name -> mutableUi.update { it.copy(keyFile = uri, keyFileName = name, error = null) } },
        onRunRestore = ::restore,
        onContinue = ::afterRestore,
        onAddKeys = { go(Step.Model) },
        onStartFresh = { mutableUi.update { it.copy(confirmFresh = true) } },
        onKeepNotes = { mutableUi.update { it.copy(confirmFresh = false) } },
        onDeleteMoved = ::deleteMoved,
        onMovedRestore = { go(Step.Restore) },
        onNotesOnly = { prepareMoved(notesOnly = true) },
        onGift = { go(Step.Gift) },
        onJoin = { go(Step.Join) },
        onChatgpt = { go(Step.Chatgpt) },
        onChatgptNext = { go(Step.Start) },
        onCopilot = { go(Step.Copilot) },
        onCopilotNext = { go(Step.Start) },
        gift = GiftActions(
            onMode = { m -> mutableUi.update { it.copy(gift = it.gift.copy(mode = m, line = null, link = "")) } },
            onLink = { v -> mutableUi.update { it.copy(gift = it.gift.copy(link = v.take(PairLink.MAX_CHARS), line = null)) } },
            onCode = ::takeGift,
            onAgain = ::giftAgain,
            onNext = { leaveGift(); go(Step.Start) },
            onBack = ::back,
        ),
        join = JoinActions(
            onMode = { m -> mutableUi.update { it.copy(join = it.join.copy(mode = m, line = null, link = "")) } },
            onLink = { v -> mutableUi.update { it.copy(join = it.join.copy(link = v.take(PairLink.MAX_CHARS), line = null)) } },
            onCode = ::takeJoin,
            onAgain = ::joinAgain,
            onRetryOpen = ::retryOpen,
            onOpen = ::openHub,
            onBack = ::back,
        ),
    )

    /**
     * A link opened from outside the app (the stock camera, a chat): shown for the person to confirm, never followed,
     * because anyone can send one. Ignored while a gift is under way.
     */
    fun offerGift(link: String) {
        val ok = PairLink.accept(link) ?: return
        val s = mutableUi.value
        if (s.gift.waiting || s.gift.state.inFlight) return
        BridgeSupervisor.forgetGift()
        go(Step.Gift)
        mutableUi.update { it.copy(gift = GiftUi(mode = GiftMode.Confirm, link = ok)) }
    }

    private fun takeGift(text: String) {
        val s = mutableUi.value
        // The scanner reads the same code many times a second: only the first one counts.
        if (s.step != Step.Gift || s.gift.waiting || s.gift.state.inFlight) return
        val link = PairLink.accept(text)
        if (link == null || !PairLink.isGift(link)) {
            mutableUi.update { it.copy(gift = it.gift.copy(line = GiftWords.NOT_A_CODE)) }
            return
        }
        val app = getApplication<Application>()
        mutableUi.update { it.copy(gift = it.gift.copy(waiting = true, line = null, link = "")) }
        viewModelScope.launch {
            // The phone's own sealed keys are checked here: the bridge cannot see them.
            if (withContext(Dispatchers.IO) { KeyVault.hasModelKey(app) }) {
                mutableUi.update { it.copy(gift = it.gift.copy(waiting = false)) }
                BridgeSupervisor.giftFailed(GiftFailure.Keyed)
                return@launch
            }
            HqServices.ensureHubRunning(app)
            BridgeSupervisor.forgetGift()
            BridgeSupervisor.startForPairing(app)
            if (BridgeSupervisor.state.value.running) BridgeSupervisor.receiveGift(link)
            else {
                pendingGift = link
                waitingJob = launch {
                    delay(BRIDGE_START_WAIT_MS)
                    if (pendingGift != null) {
                        pendingGift = null
                        mutableUi.update { it.copy(gift = it.gift.copy(waiting = false)) }
                        BridgeSupervisor.giftFailed(GiftFailure.Stopped)
                    }
                }
            }
        }
    }

    private fun takeJoin(text: String) {
        val s = mutableUi.value
        // The scanner reads the same code many times a second: only the first one counts.
        if (s.step != Step.Join || JoinLogic.phase(s.join) != JoinPhase.Taking) return
        val (code, link) = JoinLogic.code(text)
        if (link == null) {
            mutableUi.update { it.copy(join = it.join.copy(line = JoinWords.refusal(code))) }
            return
        }
        val app = getApplication<Application>()
        mutableUi.update { it.copy(join = it.join.copy(waiting = true, line = null, link = "")) }
        HqServices.ensureHubRunning(app)
        BridgeSupervisor.forgetJoin()
        BridgeSupervisor.startForPairing(app)
        if (BridgeSupervisor.state.value.running) {
            BridgeSupervisor.join(link)
        } else {
            pendingJoin = link
            joinWaitJob = viewModelScope.launch {
                delay(BRIDGE_START_WAIT_MS)
                val late = pendingJoin ?: return@launch
                pendingJoin = null
                // Sending to a bridge that is not running says so on the screen, in the join's own failure.
                BridgeSupervisor.join(late)
            }
        }
    }

    private fun joinAgain() {
        BridgeSupervisor.forgetJoin()
        mutableUi.update { it.copy(join = JoinUi()) }
    }

    /** Asks the other phone for its HQ again, for a phone that is paired but was not let in or not answered. */
    private fun retryOpen() {
        val app = getApplication<Application>()
        BridgeSupervisor.followTarget(app)?.let { BridgeSupervisor.startFollowing(app, it, BridgeSupervisor.FOLLOW_WAIT_SECS) }
    }

    /** The other phone's HQ answers: first run is over for this phone, and the shell opens on that HQ. No model key was asked for. */
    private fun openHub() {
        BridgeSupervisor.forgetJoin()
        store.finish()
        mutableUi.update { it.copy(step = null, openHub = true, join = JoinUi()) }
    }

    /** The shell has gone to the other phone's HQ. */
    fun hubOpened() = mutableUi.update { it.copy(openHub = false) }

    /** Off the join screen: a join in progress is dropped, and a pairing that never finished does not leave a follow target behind. */
    private fun leaveJoin() {
        pendingJoin = null
        joinWaitJob?.cancel()
        val app = getApplication<Application>()
        if (mutableUi.value.join.join.let { it is JoinState.Connecting || it is JoinState.ShowDigits }) BridgeSupervisor.cancelPairing()
        BridgeSupervisor.forgetJoin()
        if (BridgeSupervisor.followTarget(app) != null) BridgeSupervisor.stopFollowing(app)
        BridgeSupervisor.stopUnlessEnabled(app)
        mutableUi.update { it.copy(join = JoinUi()) }
    }

    private fun giftAgain() {
        BridgeSupervisor.forgetGift()
        mutableUi.update { it.copy(gift = GiftUi()) }
    }

    /** Off the gift screen: a gift in progress is dropped, and the bridge goes off again unless the owner has it on. */
    private fun leaveGift() {
        pendingGift = null
        waitingJob?.cancel()
        if (mutableUi.value.gift.state.inFlight) BridgeSupervisor.cancelPairing()
        BridgeSupervisor.forgetGift()
        BridgeSupervisor.stopUnlessEnabled(getApplication())
        mutableUi.update { it.copy(gift = GiftUi()) }
    }

    /**
     * Before HQ runs on a copied vault: checks the database, then makes HQ forget what belonged to the old phone.
     * hq is held stopped meanwhile, so nothing has the database open. A broken database stops here and shows frame 7.
     */
    /** Whether the moved check holds HQ stopped (until the old phone is forgotten). */
    @Volatile private var movedHold = false

    override fun onCleared() {
        // Leaving first run mid-check never keeps HQ stopped for good.
        if (movedHold) HubService.releaseHq()
        if (mutableUi.value.step == Step.Gift) leaveGift()
        // Only what waits for the bridge: a phone that has paired keeps its follow target, so the next start can finish.
        pendingJoin = null
        super.onCleared()
    }

    private fun prepareMoved(notesOnly: Boolean) {
        mutableUi.update { it.copy(movedChecking = true, error = null) }
        viewModelScope.launch {
            val app = getApplication<Application>()
            val result = withContext(Dispatchers.IO) {
                // One hold for the whole moved check: kept across a failed try, given back once it succeeds.
                val held = movedHold || HubService.holdHq()
                movedHold = held
                var forgot = false
                try {
                    if (!held) return@withContext null to false
                    val vault = Moved.vault(app)
                    if (notesOnly) MovedPhone.dropDatabase(vault)
                    val facts = MovedPhone.facts(vault)
                    forgot = facts.databaseOk && MovedPhone.forget(app)
                    facts to forgot
                } finally {
                    // Until the old phone's sign-ins are gone HQ stays stopped, so none of them works here.
                    if (held && forgot) {
                        HubService.releaseHq()
                        movedHold = false
                    }
                }
            }
            val (facts, forgot) = result
            mutableUi.update {
                it.copy(
                    movedChecking = false, movedFacts = facts ?: it.movedFacts, movedForgot = forgot,
                    error = if (facts != null && facts.databaseOk && !forgot) app.getString(R.string.moved_forget_failed) else null,
                )
            }
            if (notesOnly && forgot) go(Step.Model)
            else if (facts != null && !facts.databaseOk && mutableUi.value.step != Step.Moved) go(Step.Moved)
        }
    }

    private fun deleteMoved() {
        mutableUi.update { it.copy(busy = true, confirmFresh = false) }
        viewModelScope.launch {
            val app = getApplication<Application>()
            withContext(Dispatchers.IO) {
                val held = HubService.holdHq()
                try {
                    Moved.vault(app).deleteRecursively()
                } finally {
                    if (held) HubService.releaseHq()
                }
            }
            store.forgetMoved()
            mutableUi.update { it.copy(busy = false, moved = false, movedFacts = null, movedForgot = false) }
            go(Step.Welcome)
        }
    }

    private fun go(target: Step) {
        val step = if (target == Step.Chat || target == Step.Notify) Step.Start else target
        store.save(step)
        mutableUi.update { it.copy(step = step, error = null, checkResult = null, restored = false, words = "", notice = null) }
    }

    private fun back() {
        val from = mutableUi.value.step ?: Step.Welcome
        if (from == Step.Gift) leaveGift()
        if (from == Step.Join) leaveJoin()
        go(FirstRunLogic.back(from, mutableUi.value.moved))
    }

    private fun check() {
        val s = mutableUi.value
        val problem = KeyShape.keyProblem(s.key) ?: if (s.provider.needsBaseUrl) KeyShape.baseUrlProblem(s.baseUrl) else null
        if (problem != null) {
            mutableUi.update { it.copy(error = problem) }
            return
        }
        mutableUi.update { it.copy(checking = true, error = null, checkResult = null) }
        viewModelScope.launch {
            val status = KeyCheck.status(KeyCheck.request(s.provider, s.key, s.baseUrl))
            // A key, service or address changed while the check was out was not the one checked.
            mutableUi.update { it.copy(checking = false, checkResult = if (it.sameKeyAs(s)) KeyCheck.message(status) else null) }
        }
    }

    private fun modelNext() {
        val s = mutableUi.value
        if (s.key.isEmpty()) {
            // Coming back to this step with a key already sealed: nothing to paste again.
            viewModelScope.launch {
                val stored = withContext(Dispatchers.IO) { KeyVault.hasModelKey(getApplication<Application>()) }
                if (stored) go(Step.Start) else mutableUi.update { it.copy(error = FirstRunWords.ERR_KEY_EMPTY) }
            }
            return
        }
        val problem = KeyShape.keyProblem(s.key)
            ?: if (s.provider.needsBaseUrl) KeyShape.baseUrlProblem(s.baseUrl) ?: KeyShape.modelProblem(s.modelName) else null
        if (problem != null) {
            mutableUi.update { it.copy(error = problem) }
            return
        }
        mutableUi.update { it.copy(busy = true, error = null) }
        viewModelScope.launch {
            val failure: String? = withContext(Dispatchers.IO) {
                val config: String? = if (s.provider.needsBaseUrl) ConfigYaml.apply(File(getApplication<Application>().filesDir, "hqhome/config.yaml"), s.baseUrl, s.modelName, s.provider.credential) else null
                if (config != null) config
                else if (KeyVault.put(getApplication(), s.provider.credential, s.key) != null) FirstRunWords.ERR_NOT_SAVED
                else null
            }
            if (failure == null) {
                mutableUi.update { it.copy(busy = false, key = "", checkResult = null) }
                go(Step.Start)
            } else {
                mutableUi.update { it.copy(busy = false, error = failure) }
            }
        }
    }

    private fun start() {
        mutableUi.update { it.copy(busy = true, error = null) }
        viewModelScope.launch {
            val app = getApplication<Application>()
            val s = mutableUi.value
            // HQ must not run on a copied vault until the old phone's sign-ins are cleared.
            if (s.moved && !s.movedForgot && !withContext(Dispatchers.IO) { MovedPhone.forget(app) }) {
                mutableUi.update { it.copy(busy = false, error = app.getString(R.string.moved_forget_failed)) }
                return@launch
            }
            val failed = withContext(Dispatchers.IO) {
                try {
                    HubService.switchMode(getApplication(), true)
                    false
                } catch (_: IOException) {
                    true
                }
            }
            if (failed) {
                mutableUi.update { it.copy(busy = false, error = "The run mode could not be saved. Try again.") }
            } else {
                store.finish()
                mutableUi.update { it.copy(busy = false, step = null, moved = false) }
            }
        }
    }

    private fun restore() {
        val s = mutableUi.value
        val backup = s.backup
        val secret: BackupSecret? = when {
            backup == null -> null
            s.secretKind == SecretKind.KeyFile -> s.keyFile?.let { BackupSecret.KeyFile(it) }
            s.secretKind == SecretKind.Words -> BackupSecret.Words(s.words)
            else -> BackupSecret.Passphrase(s.passphrase)
        }
        // A notes copy saved by safe mode is a plain .zip and needs no secret (N6).
        val isCopy = backup != null && RestoreLogic.isZipUri(getApplication(), backup)
        val problem = when {
            backup == null -> FirstRunWords.RESTORE_NEEDS_FILE
            isCopy -> null
            else -> when (RestoreLogic.problemFor(s.secretKind, if (s.secretKind == SecretKind.Words) s.words else s.passphrase, s.keyFile != null)) {
                RestoreProblem.None -> null
                RestoreProblem.NeedsWords -> getApplication<Application>().getString(R.string.restore_words_needed)
                RestoreProblem.PassphraseShort -> FirstRunWords.ERR_PASSPHRASE_SHORT
                RestoreProblem.NeedsKey -> FirstRunWords.RESTORE_NEEDS_KEY
            }
        }
        if (problem != null || backup == null || (secret == null && !isCopy)) {
            mutableUi.update { it.copy(error = problem ?: FirstRunWords.RESTORE_NEEDS_FILE) }
            return
        }
        mutableUi.update { it.copy(restoring = true, error = null) }
        viewModelScope.launch {
            val outcome = Restore.run(getApplication(), backup, secret ?: BackupSecret.Passphrase(""))
            mutableUi.update {
                when (outcome) {
                    RestoreOutcome.Done -> it.copy(restoring = false, restored = true, words = "", passphrase = "", keyFile = null, keyFileName = null)
                    is RestoreOutcome.Failed -> it.copy(restoring = false, error = FirstRunWords.restoreFailedWith(outcome.reason))
                }
            }
            if (outcome == RestoreOutcome.Done) store.save(FirstRunLogic.afterRestore(withContext(Dispatchers.IO) { KeyVault.hasModelKey(getApplication<Application>()) }))
        }
    }

    /**
     * Next, after a restore. Sign-ins never travel in a backup, so with none on this phone the person goes to the model
     * step, told why, rather than to a Start that would open a chat nothing answers.
     */
    private fun afterRestore() {
        viewModelScope.launch {
            val keyed = withContext(Dispatchers.IO) { KeyVault.hasModelKey(getApplication<Application>()) }
            val target = FirstRunLogic.afterRestore(keyed)
            go(target)
            if (target == Step.Model) mutableUi.update { it.copy(notice = CopilotWords.RESTORED_NO_KEY) }
        }
    }
}

class FirstRunActions(
    val onNewHq: () -> Unit,
    val onRestore: () -> Unit,
    val onBack: () -> Unit,
    val onProvider: (Provider) -> Unit,
    val onKey: (String) -> Unit,
    val onShowKey: () -> Unit,
    val onBaseUrl: (String) -> Unit,
    val onModelName: (String) -> Unit,
    val onCheck: () -> Unit,
    val onModelNext: () -> Unit,
    val onStart: () -> Unit,
    val onBackup: (Uri, String?) -> Unit,
    val onSecretKind: (SecretKind) -> Unit,
    val onWords: (String) -> Unit,
    val onPassphrase: (String) -> Unit,
    val onKeyFile: (Uri, String?) -> Unit,
    val onRunRestore: () -> Unit,
    val onContinue: () -> Unit,
    val onAddKeys: () -> Unit = {},
    val onStartFresh: () -> Unit = {},
    val onKeepNotes: () -> Unit = {},
    val onDeleteMoved: () -> Unit = {},
    val onMovedRestore: () -> Unit = {},
    val onNotesOnly: () -> Unit = {},
    val onGift: () -> Unit = {},
    val onJoin: () -> Unit = {},
    val onChatgpt: () -> Unit = {},
    val onChatgptNext: () -> Unit = {},
    val onCopilot: () -> Unit = {},
    val onCopilotNext: () -> Unit = {},
    val gift: GiftActions? = null,
    val join: JoinActions? = null,
)

private const val BRIDGE_START_WAIT_MS = 30_000L
