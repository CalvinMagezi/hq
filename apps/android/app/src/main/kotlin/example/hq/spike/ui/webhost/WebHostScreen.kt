package example.hq.spike.ui.webhost

import example.hq.spike.data.Clip
import example.hq.spike.ui.pairing.PairingWords
import example.hq.spike.talk.TalkActivity
import android.widget.Toast
import android.content.Context
import android.content.ClipboardManager
import android.annotation.SuppressLint
import android.app.AlertDialog
import android.content.ActivityNotFoundException
import android.content.Intent
import android.graphics.Bitmap
import android.net.Uri
import android.os.SystemClock
import android.webkit.JsPromptResult
import android.webkit.JsResult
import android.webkit.RenderProcessGoneDetail
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.key
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.res.stringResource
import example.hq.spike.R
import example.hq.spike.data.Connection
import example.hq.spike.ui.shell.NothingYet
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import example.hq.spike.HubService
import example.hq.spike.ServerProof
import example.hq.spike.bridge.BridgeSupervisor
import example.hq.spike.bridge.FollowSession
import example.hq.spike.bridge.FollowState
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqServices
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import example.hq.spike.ui.chat.blocks.IconAction
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.shell.consumeTouches
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.asHeading
import example.hq.spike.ui.theme.Mts
import example.hq.spike.data.notifications

private val PROGRESS_HEIGHT = 4.dp
private const val FULL = 100
private const val WAITING_PROGRESS = 5
/** How long the mirrored page is given to take words left for it. */
private const val WORDS_WAIT_MS = 15_000L
private const val POLL_MS = 500L
/** How long HQ is waited for: when the screen opens or the token changes it may be starting or restarting; after a tap it is not. */
private const val PATIENT_MS = 20_000L
private const val QUICK_MS = 2_000L
/** An origin nothing matches, for a hub page asked for while no port is open. */
private const val NO_ORIGIN = "http://127.0.0.1:0"

/** True once HQ answers; [authed] also wants it to take the current token, which a restarting hq may not yet. */
private suspend fun waitForHq(client: HqClient, authed: Boolean, giveUpMs: Long): Boolean {
    val end = SystemClock.elapsedRealtime() + giveUpMs
    while (true) {
        if (client.healthy() && (!authed || runCatching { client.notifications("pending", 1) }.isSuccess)) return true
        if (SystemClock.elapsedRealtime() >= end) return false
        delay(POLL_MS)
    }
}

/**
 * A page of the web app (Usage, Board, Timeline) under the app's own bar. Only the local hq loads here, signed in without
 * the token ever being in an address; any other link opens in the browser, and Back walks the page's history before it closes this screen.
 *
 * The mirrored HQ ([WebPage.Hub]) has no bar: it looks like the phone it comes from. With [onBackAtRoot] set (the app opened on
 * it), Back on its first page does what Back does on that phone, as long as the page itself offers the way out ([onClose] is
 * what that way out calls); an older HQ that does not offer it still closes on Back, so nobody is left inside.
 */
@SuppressLint("SetJavaScriptEnabled")
@Composable
fun WebHostScreen(page: WebPage, onClose: () -> Unit, onStartHq: () -> Unit = {}, onNotes: () -> Unit = {}, entry: String? = null, onExternal: ((String) -> Unit)? = null, onBackAtRoot: (() -> Unit)? = null, turn: Int = 0, words: String? = null, onWordsHanded: () -> Unit = {}, onLink: (String) -> Unit = {}) {
    val context = LocalContext.current
    var progress by remember { mutableIntStateOf(0) }
    var failed by remember { mutableStateOf(false) }
    var renderGone by remember { mutableStateOf(false) }
    var canBack by remember { mutableStateOf(false) }
    val state = remember { HostState() }
    val chooser = remember { arrayOfNulls<ValueCallback<Array<Uri>>>(1) }
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.GetMultipleContents()) { uris ->
        chooser[0]?.onReceiveValue(uris.toTypedArray())
        chooser[0] = null
    }
    // A new WebView replaces one whose renderer died: the old one cannot be loaded again.
    var generation by remember { mutableIntStateOf(0) }
    val web = remember(generation, page) {
        WebView(context).apply {
            setBackgroundColor(android.graphics.Color.BLACK)
            settings.javaScriptEnabled = true
            settings.domStorageEnabled = true
            settings.allowFileAccess = false
            settings.allowContentAccess = false
            settings.setSupportZoom(true)
            settings.builtInZoomControls = true
            settings.displayZoomControls = false
            settings.mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
            // Only the Send page gets the clipboard: every frame in the WebView can call a bridge, and this page shows no frames.
            if (page == WebPage.Send) addJavascriptInterface(PhoneClipboard(context.applicationContext), PhoneClipboard.NAME)
        }
    }

    // The hub page shows another phone's HQ through a loopback port of the bridge; every other page is this phone's own.
    val following = page == WebPage.Hub
    fun originNow(): String = if (following) FollowSession.origin() ?: NO_ORIGIN else WebHost.ORIGIN
    val client = remember { HqServices.get(context.applicationContext).client }
    val scope = rememberCoroutineScope()
    val loading = remember { arrayOfNulls<Job>(1) }
    val dialog = remember { arrayOfNulls<Pair<AlertDialog, JsResult>>(1) }

    /**
     * Signs the page in, then loads it: the token is written into the local hq's own storage from a blank page of that origin.
     * HQ is asked first, because the web app's offline cache would otherwise show an old page and hide that HQ is not answering.
     */
    fun start(patient: Boolean = false, newToken: Boolean = false) {
        failed = false
        renderGone = false
        // A sliver of the line shows while HQ is waited for.
        progress = WAITING_PROGRESS
        // A load still under way is ended first, so a slow answer from an earlier one cannot cover this page or load it twice,
        // and a blank sign-in page still loading cannot be left in the page's history.
        loading[0]?.cancel()
        state.reset()
        web.stopLoading()
        loading[0] = scope.launch {
            val origin = originNow()
            val token: String
            if (following) {
                // The port is the bridge's own, opened to one paired device that proved its key, and the sign-in came from that device: there is
                // no local hq to ask or to prove.
                token = FollowSession.token() ?: run { failed = true; progress = 0; return@launch }
                if (FollowSession.origin() == null) { failed = true; progress = 0; return@launch }
            } else {
                if (!waitForHq(client, authed = newToken, giveUpMs = if (patient) PATIENT_MS else QUICK_MS)) { failed = true; progress = 0; return@launch }
                token = try { HubService.token(context) } catch (e: IllegalStateException) { failed = true; progress = 0; return@launch }
                // The page reads the token from its origin's storage, so it is written only once the server there has just proved it is this phone's hq.
                if (!withContext(Dispatchers.IO) { ServerProof.proveNow(origin, token) }) { failed = true; progress = 0; return@launch }
            }
            state.script = if (following) WebHost.tokenScript(token) + ";" + WebHost.MIRROR_SCRIPT else WebHost.tokenScript(token)
            if (following) BridgeSupervisor.state.value.link?.let { state.script += ";" + WebHost.linkScript(it.path, it.rttMs, it.heardSecs) }
            if (following && words != null) {
                state.words = words
                state.script += ";" + WebHost.wordsScript(words)
            }
            state.hopping = true
            web.loadDataWithBaseURL(origin + "/", "<html></html>", "text/html", "utf-8", null)
        }
    }

    web.webViewClient = object : WebViewClient() {
        override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
            val url = request.url.toString()
            if (following && WebHost.leavesMirror(url, originNow())) {
                if (request.isForMainFrame) onClose()
                return true
            }
            if (following && WebHost.asksTalk(url, originNow())) {
                if (request.isForMainFrame) context.startActivity(TalkActivity.intent(context))
                return true
            }
            if (WebHost.opensHere(page, url)) {
                if (request.isForMainFrame) onLink(url)
                return true
            }
            if (WebHost.opensNotes(url, originNow())) { onNotes(); return true }
            if (WebHost.allows(url, originNow())) return false
            // A screen that wants the address Claude is sent back to takes it instead of opening a browser that cannot finish the connection.
            if (onExternal != null && url.startsWith("https://")) { onExternal(url); return true }
            if (WebHost.opensInBrowser(url)) {
                try { context.startActivity(Intent(Intent.ACTION_VIEW, request.url).addCategory(Intent.CATEGORY_BROWSABLE)) } catch (e: ActivityNotFoundException) { }
            }
            return true
        }

        override fun onPageStarted(view: WebView, url: String?, favicon: Bitmap?) {
            if (!state.hopping) failed = false
        }

        override fun onPageFinished(view: WebView, url: String?) {
            if (state.hopping) {
                state.hopping = false
                val script = state.script.also { state.script = "" }
                view.evaluateJavascript(script) {
                    state.clearHistory = true
                    view.loadUrl(entry?.let { originNow() + it } ?: WebHost.url(page, originNow()))
                    state.words?.let { left ->
                        state.words = null
                        onWordsHanded()
                        view.postDelayed({ view.evaluateJavascript(WebHost.WORDS_TAKEN_SCRIPT) { taken -> if (taken != "1") keepOnClipboard(context, left) } }, WORDS_WAIT_MS)
                    }
                }
                return
            }
            if (state.clearHistory) { state.clearHistory = false; view.clearHistory() }
            canBack = view.canGoBack()
            progress = FULL
        }

        // Back is the page's own only once the first real page is the oldest entry: before that it would reach the blank page.
        override fun doUpdateVisitedHistory(view: WebView, url: String?, isReload: Boolean) { canBack = view.canGoBack() && !state.hopping && !state.clearHistory }

        // The renderer shares this app's process: a crash it caused would take hq with it, so it ends here with the failure screen.
        override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
            loading[0]?.cancel()
            state.reset()
            renderGone = true
            failed = true
            progress = 0
            canBack = false
            generation++
            return true
        }

        override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
            if (request.isForMainFrame && !state.hopping) failed = true
        }
    }
    web.webChromeClient = object : WebChromeClient() {
        override fun onProgressChanged(view: WebView, newProgress: Int) { if (!state.hopping) progress = newProgress }

        override fun onJsAlert(view: WebView, url: String?, message: String?, result: JsResult): Boolean {
            dialog[0] = AlertDialog.Builder(context).setMessage(message).setPositiveButton(android.R.string.ok) { _, _ -> result.confirm() }.setOnCancelListener { result.cancel() }.show() to result
            return true
        }

        override fun onJsConfirm(view: WebView, url: String?, message: String?, result: JsResult): Boolean {
            dialog[0] = AlertDialog.Builder(context).setMessage(message).setPositiveButton(android.R.string.ok) { _, _ -> result.confirm() }
                .setNegativeButton(android.R.string.cancel) { _, _ -> result.cancel() }.setOnCancelListener { result.cancel() }.show() to result
            return true
        }

        // A page asking for text is not something HQ's pages do; it is answered with a cancel rather than shown.
        override fun onJsPrompt(view: WebView, url: String?, message: String?, defaultValue: String?, result: JsPromptResult): Boolean { result.cancel(); return true }

        override fun onShowFileChooser(view: WebView, callback: ValueCallback<Array<Uri>>, params: FileChooserParams): Boolean {
            chooser[0]?.onReceiveValue(null)
            chooser[0] = callback
            val type = params.acceptTypes.firstOrNull { it.isNotBlank() } ?: "*/*"
            return try { picker.launch(type); true } catch (e: ActivityNotFoundException) { chooser[0] = null; callback.onReceiveValue(null); true }
        }
    }

    val hq by remember { HqServices.get(context.applicationContext).status }.collectAsState()
    // The shown HQ's port changes when the bridge restarts, so the page loads again then.
    val shownPort by remember { BridgeSupervisor.state }.collectAsState()
    val followKey = if (following) (shownPort.follow as? FollowState.Showing)?.port else null
    LaunchedEffect(page, entry, followKey, turn) { start(patient = true) }
    val link = if (following) shownPort.link else null
    LaunchedEffect(link) {
        if (link != null && !state.hopping) web.evaluateJavascript(WebHost.linkScript(link.path, link.rttMs, link.heardSecs), null)
    }
    // A page that could not load comes by itself once HQ answers.
    LaunchedEffect(hq) { if (!following && hq == Connection.Connected && failed && !renderGone) start(patient = true) }
    DisposableEffect(web) {
        // A new token (after "Sign out everywhere" or a recovery) is loaded in at once, so the page is not left signed out.
        val onNewToken = Runnable { if (!following) web.post { start(patient = true, newToken = true) } }
        HubService.addTokenListener(onNewToken)
        onDispose {
            HubService.removeTokenListener(onNewToken)
            loading[0]?.cancel()
            dialog[0]?.let { (d, r) -> runCatching { d.dismiss(); r.cancel() } }
            chooser[0]?.onReceiveValue(null)
            chooser[0] = null
            web.stopLoading()
            web.destroy()
        }
    }
    LifecycleEventEffect(Lifecycle.Event.ON_PAUSE) { web.onPause() }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { web.onResume() }
    BackHandler {
        if (onBackAtRoot == null || failed) onClose()
        else web.evaluateJavascript(WebHost.OFFERS_LEAVE_SCRIPT) { offers -> if (offers == "\"1\"") onBackAtRoot() else onClose() }
    }
    BackHandler(enabled = canBack && !failed) { web.goBack() }

    Column(Modifier.fillMaxSize().background(Mts.Surface000).consumeTouches().statusBarsPadding().navigationBarsPadding().imePadding()) {
        if (!following) {
            Row(Modifier.fillMaxWidth().heightIn(min = 64.dp).padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                IconAction(HqIcons.ArrowBack, stringResource(R.string.search_back), iconSize = 24.dp) { if (canBack && !failed) web.goBack() else onClose() }
                Column(Modifier.weight(1f).padding(start = 4.dp)) {
                    Text(stringResource(page.title), style = HqType.ScreenTitle, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.asHeading())
                    Text(stringResource(page.subtitle), style = HqType.Caption, color = Mts.InkMuted, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
                IconAction(HqIcons.RotateCw, stringResource(R.string.web_reload), iconSize = 24.dp) { start() }
            }
            Box(Modifier.fillMaxWidth().height(PROGRESS_HEIGHT).background(if (progress in 1 until FULL) Mts.Surface100 else Mts.Surface000)) {
                if (progress in 1 until FULL) Box(Modifier.fillMaxWidth(progress / FULL.toFloat()).fillMaxHeight().background(Mts.BrandBlue))
            }
        }
        Box(Modifier.weight(1f).fillMaxWidth().background(Mts.Surface000)) {
            key(web) { AndroidView(factory = { web }, modifier = Modifier.fillMaxSize()) }
            if (following && progress in 1 until FULL) Box(Modifier.fillMaxWidth(progress / FULL.toFloat()).height(PROGRESS_HEIGHT).background(Mts.BrandBlue))
            val pageName = stringResource(page.title)
            when {
                renderGone && failed -> NothingYet(stringResource(R.string.web_render_gone), "", stringResource(R.string.web_try_again)) { start() }
                !following && hq is Connection.Stopped -> NothingYet(stringResource(R.string.web_opens_when_up, pageName), stringResource(R.string.web_wait_stopped), stringResource(R.string.web_start_hq), onStartHq)
                !following && (hq is Connection.Starting || hq is Connection.Restarting) -> NothingYet(stringResource(R.string.web_opens_when_up, pageName), stringResource(R.string.web_wait_starting))
                failed -> NothingYet(stringResource(R.string.web_load_no_reply, pageName), "", stringResource(R.string.web_try_again)) { start() }
            }
        }
    }
}

/** Words the other HQ's page did not take are never dropped: they go on the clipboard, and it is said. */
private fun keepOnClipboard(context: Context, words: String) {
    context.getSystemService(ClipboardManager::class.java)?.setPrimaryClip(Clip.of("HQ", words))
    Toast.makeText(context, PairingWords.FOLLOW_WORDS_COPIED, Toast.LENGTH_LONG).show()
}

/** Where the sign-in hop has got to: the blank page is loading, or the real one is. */
private class HostState {
    var hopping = false
    var script = ""
    var words: String? = null
    var clearHistory = false

    fun reset() { hopping = false; script = ""; words = null; clearHistory = false }
}
