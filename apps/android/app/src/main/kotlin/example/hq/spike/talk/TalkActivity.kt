package example.hq.spike.talk

import android.Manifest
import android.content.ActivityNotFoundException
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.lifecycleScope
import example.hq.spike.LinkActivity
import example.hq.spike.R
import example.hq.spike.ShellActivity
import example.hq.spike.ShownHq
import example.hq.spike.data.Clip
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqServices
import example.hq.spike.data.HqUnavailable
import example.hq.spike.download.DlState
import example.hq.spike.download.DownloadRules
import example.hq.spike.download.Downloads
import example.hq.spike.download.Item
import example.hq.spike.download.Op
import example.hq.spike.download.perform
import example.hq.spike.ui.inbox.InboxDetails
import example.hq.spike.ui.inbox.InboxViewModel
import example.hq.spike.ui.inbox.NeedsTray
import example.hq.spike.ui.inbox.NeedsTrayPage
import example.hq.spike.ui.pairing.PillButton
import example.hq.spike.ui.shell.Links
import example.hq.spike.ui.shell.Words
import example.hq.spike.ui.theme.HqTheme
import example.hq.spike.ui.theme.Mts
import example.hq.spike.ui.webhost.WebHostScreen
import example.hq.spike.ui.webhost.WebPage
import example.hq.spike.voice.AssistantRole
import example.hq.spike.voice.SheetLock
import example.hq.spike.voice.VoiceEngines
import example.hq.spike.update.AppVisibility
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** The live talk. The microphone is open only while this screen is in front: leaving it ends the talk, which HQ then saves. */
class TalkActivity : ComponentActivity() {
    private val lock = SheetLock(this)
    private val session by lazy { Talks.session(this) }
    /** What is still to download, or null while the phone is being looked at. */
    private val missing = mutableStateOf<List<Item>?>(null)
    private val voice = mutableStateOf(TalkSpeaker.entries.first())
    private val older = mutableStateOf(false)
    private val usual = mutableStateOf<TalkUsual.Usual?>(null)
    private val micOff = mutableStateOf(false)
    private val note = mutableStateOf<String?>(null)
    private val away = mutableStateOf<TalkAway?>(null)
    private var beginOnResume = false
    /** The app's own cards, read only once something waits: a yes is given on them, over the talk. */
    private val inbox: InboxViewModel by viewModels()
    /** The card shown over the talk: its id, or empty for whatever has waited longest. */
    private val cardAt = mutableStateOf<String?>(null)

    private val askMic = registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        micOff.value = !granted
        if (granted) begin()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge(statusBarStyle = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT), navigationBarStyle = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT))
        HqServices.ensureHubRunning(this)
        voice.value = Talks.voice(this)
        older.value = Talks.older(this)
        session.clear()
        setContent {
            HqTheme {
                val state by session.state.collectAsState()
                val downloads by Downloads.states.collectAsState()
                val placing by TalkPlacing.state.collectAsState()
                val live = state.phase == TalkPhase.Opening || state.phase == TalkPhase.On || state.phase == TalkPhase.Closing
                val awake = live || placing is TalkPlacing.State.On
                LaunchedEffect(awake) {
                    if (awake) window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON) else window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                }
                LaunchedEffect(state.phase) {
                    if (state.phase == TalkPhase.Over) {
                        usual.value = Talks.usual(this@TalkActivity)
                        older.value = Talks.older(this@TalkActivity)
                    }
                }
                // A part has arrived: put it in place and ask for the next one.
                val arrived = downloads.filterKeys { it in TalkParts.IDS }.filterValues { it is DlState.Done }.keys
                LaunchedEffect(arrived) { if (arrived.isNotEmpty()) look(goOn = true) }
                if (lock.open.value) TalkScreen(
                    state, TalkSetup(missing.value, missing.value?.firstOrNull()?.let { downloads[it.id] } ?: DlState.Ready, voice.value, older.value, usual.value, micOff.value, away.value, placing), note.value,
                    TalkActions(
                        onClose = ::finish, onStart = ::startPressed, onOp = ::download, onPlaceAgain = { lifecycleScope.launch { look(goOn = true) } }, onVoice = { Talks.setVoice(this, it); voice.value = it; older.value = false }, onAway = { on -> away { it.setTalkAway(on = on) } }, onAwayModel = { id -> away { it.setTalkAway(model = id) } }, onAct = session::act, onEnd = session::end,
                        onOpenChat = { openChat("hq://chat") }, onWaiting = { cardAt.value = it.orEmpty() }, onForget = ::forget, onCopy = ::copy, onAppInfo = ::appInfo,
                    ),
                )
                if (lock.open.value) cardAt.value?.let { if (ShownHq.target(this) == null) Cards(it) else FarCards(it) }
            }
        }
        away { it.talkAway() }
        beginOnResume = true
        usual.value = Talks.usual(this)
    }

    /** What waits, on the cards the rest of the app uses. The talk goes on under them. */
    @Composable
    private fun Cards(at: String) {
        val ui by inbox.state.collectAsState()
        val close = { cardAt.value = null }
        val waits = NeedsTray.ids(ui).isNotEmpty()
        LaunchedEffect(Unit) {
            inbox.refreshNow()
            // Answered in the meantime, so there is nothing to show.
            if (NeedsTray.ids(inbox.state.value).isEmpty()) close()
        }
        if (waits) NeedsTrayPage(ui, inbox.actions, at, onAt = { cardAt.value = it }, onClose = close)
        ui.details?.let { card ->
            InboxDetails(card, ui.answering[card.id], ui.offline, inbox.actions, starters = ui.sandboxStarters) { inbox.actions.onDetails(null) }
        }
        // The page that offers more of the same belongs to Needs you, not to a talk.
        LaunchedEffect(ui.allowed) { if (ui.allowed != null) inbox.actions.onAllowedDone() }
    }

    /** What waits on the other device's HQ, on its own page: this device's cards are not the ones the talk is about. */
    @Composable
    private fun FarCards(at: String) {
        val close = { cardAt.value = null }
        Column(Modifier.fillMaxSize().background(Mts.Surface000).statusBarsPadding()) {
            Box(Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) { PillButton(stringResource(R.string.talk_back), primary = false, onClick = close) }
            Box(Modifier.weight(1f)) {
                WebHostScreen(page = WebPage.Hub, onClose = close, entry = if (at.isEmpty()) "/inbox" else "/inbox/" + Uri.encode(at))
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        beginOnResume = true
    }

    override fun onResume() {
        super.onResume()
        AppVisibility.talking = true
        if (lock.asking) return
        lock.openThen {
            if (AssistantRole.micAllowed(this)) micOff.value = false
            val begin = beginOnResume
            beginOnResume = false
            lifecycleScope.launch {
                val waited = look()
                // Opened to talk: with everything here there is nothing to press first. After a wait the owner may have left, so they press Start.
                if (begin && !waited && missing.value?.isEmpty() == true && AssistantRole.micAllowed(this@TalkActivity)) begin()
            }
        }
    }

    override fun onStop() {
        super.onStop()
        AppVisibility.talking = false
        if (!isChangingConfigurations) session.end()
        VoiceEngines.speechReady(this).left()
    }

    /**
     * Says what is on the phone, puts in place what has arrived, and says it again. True when there was something to wait for. With
     * [goOn] the next download starts: the owner asked for all of it.
     */
    private suspend fun look(goOn: Boolean = false): Boolean {
        val parts = TalkParts(applicationContext)
        val arrived = withContext(Dispatchers.IO) {
            missing.value = parts.missing()
            parts.arrived()
        }
        if (arrived) {
            TalkPlacing.run(applicationContext)
            missing.value = withContext(Dispatchers.IO) { parts.missing() }
        }
        // Only one nobody has touched: a download the owner paused or cancelled stays that way.
        if (goOn && !TalkParts.busy(Downloads.states.value)) missing.value?.firstOrNull()?.takeIf { (Downloads.states.value[it.id] ?: DlState.Ready) == DlState.Ready }?.let { download(it, Op.Download) }
        return arrived
    }

    /** What the owner tapped. A yes to the voice brings the small parts along beside it, so there is no second wait. */
    private fun download(item: Item, op: Op) {
        Downloads.engine(this, item).perform(op)
        if (op == Op.Download) missing.value.orEmpty().filter { it.id != item.id && !DownloadRules.isBig(it.size) }.forEach { Downloads.engine(this, it).perform(op) }
    }

    private fun startPressed() {
        if (AssistantRole.micAllowed(this)) return begin()
        if (micOff.value && !shouldShowRequestPermissionRationale(Manifest.permission.RECORD_AUDIO)) return appInfo()
        AssistantRole.markMicAsked(this)
        askMic.launch(Manifest.permission.RECORD_AUDIO)
    }

    private fun begin() {
        note.value = null
        session.begin()
    }

    private fun openChat(link: String) {
        // While this device shows another HQ, the talk was with that one, so its chat is what opens.
        startActivity(Intent(this, ShellActivity::class.java).setData(Uri.parse(link)).putExtra(Links.EXTRA, link).putExtra(LinkActivity.OUTSIDE, ShownHq.target(this) != null).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP))
        finish()
    }

    private fun appInfo() {
        try {
            startActivity(AssistantRole.appInfo(this))
        } catch (_: ActivityNotFoundException) {
            // The screen already says where to go.
        }
    }

    private fun forget() {
        val id = session.state.value.id ?: return
        lifecycleScope.launch {
            note.value = try {
                TalkHq.client(applicationContext).forgetTalk(id)
                getString(R.string.talk_over_forgotten)
            } catch (_: HqUnavailable) {
                getString(if (ShownHq.target(applicationContext) != null) R.string.talk_phone_no_far_hq else R.string.talk_phone_no_hq)
            }
        }
    }

    /** What HQ holds for a talk without a computer, asked or changed. Left as it is when HQ does not answer. */
    private fun away(ask: suspend (HqClient) -> TalkAway) {
        lifecycleScope.launch {
            try {
                away.value = ask(TalkHq.client(applicationContext))
            } catch (_: HqUnavailable) {
                // The choice stays where it was, which is what holds.
            }
        }
    }

    private fun copy() {
        val words = TalkWords.plain(Words.of(this), session.state.value.lines)
        getSystemService(ClipboardManager::class.java)?.setPrimaryClip(Clip.of(getString(R.string.talk_title), words))
        note.value = getString(R.string.talk_over_copied)
    }

    companion object {
        fun intent(context: Context): Intent = Intent(context, TalkActivity::class.java)
    }
}
