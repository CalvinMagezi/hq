package example.hq.spike

import android.content.Intent
import android.graphics.Color
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.lifecycle.lifecycleScope
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import kotlinx.coroutines.launch
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import example.hq.spike.ui.tasks.Snack
import androidx.compose.runtime.produceState
import kotlinx.coroutines.delay
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import example.hq.spike.data.HqServices
import example.hq.spike.data.StreamMark
import example.hq.spike.data.StreamStatus
import example.hq.spike.data.WorkItem
import example.hq.spike.ui.chat.LocalJobNow
import example.hq.spike.ui.work.JobNow
import example.hq.spike.ui.work.WorkScreen
import example.hq.spike.ui.work.WorkUi
import example.hq.spike.ui.work.WorkViewModel
import example.hq.spike.data.Connection
import example.hq.spike.ui.chat.ChatOverlays
import example.hq.spike.ui.chat.ChatScreen
import example.hq.spike.ui.chat.TopicsScreen
import example.hq.spike.ui.shell.LocalGoTo
import example.hq.spike.ui.notes.NotesViewModel
import example.hq.spike.ui.notes.NotesUi
import example.hq.spike.ui.notes.NotesOverlays
import example.hq.spike.ui.helpers.HelperOverlays
import example.hq.spike.ui.helpers.HelpersScreen
import example.hq.spike.ui.helpers.HelpersUi
import example.hq.spike.ui.helpers.HelpersViewModel
import example.hq.spike.ui.helpers.helpersFixture
import example.hq.spike.ui.inbox.CardKind
import example.hq.spike.ui.settings.SettingsHost
import example.hq.spike.ui.settings.SettingsPage
import example.hq.spike.ui.settings.SettingsViewModel
import example.hq.spike.ui.settings.settingsFixture
import example.hq.spike.ui.inbox.InboxCard
import example.hq.spike.ui.inbox.AllowedPage
import example.hq.spike.ui.inbox.ChatNeeds
import example.hq.spike.ui.inbox.needsOfChat
import example.hq.spike.ui.inbox.resolvedOfChat
import example.hq.spike.ui.inbox.InboxDetails
import example.hq.spike.ui.inbox.InboxScreen
import example.hq.spike.ui.inbox.SignOutAsk
import example.hq.spike.ui.firstrun.NotifUpgraderSheet
import example.hq.spike.ui.inbox.InboxUi
import example.hq.spike.ui.inbox.InboxViewModel
import example.hq.spike.ui.inbox.inboxFixture
import example.hq.spike.ui.notes.NotesHome
import example.hq.spike.ui.search.SearchGoes
import example.hq.spike.ui.search.SearchScreen
import example.hq.spike.ui.webhost.LocalOpenWeb
import example.hq.spike.ui.webhost.WebHostScreen
import example.hq.spike.ui.webhost.WebPage
import example.hq.spike.ui.search.SearchUi
import example.hq.spike.ui.search.SearchViewModel
import example.hq.spike.ui.tasks.QuickAddSheet
import example.hq.spike.ui.tasks.BriefingPage
import androidx.compose.foundation.layout.size
import androidx.compose.material3.IconButton
import androidx.compose.material3.Icon
import example.hq.spike.ui.theme.Mts
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.tasks.TasksLogic
import example.hq.spike.ui.tasks.TaskTab
import example.hq.spike.ui.tasks.TaskScope
import example.hq.spike.ui.tasks.TaskFilters
import example.hq.spike.ui.tasks.TaskFilterWords
import example.hq.spike.ui.tasks.TaskFilterSheet
import example.hq.spike.ui.tasks.TaskPage
import example.hq.spike.ui.tasks.TasksScreen
import example.hq.spike.ui.tasks.TasksUi
import example.hq.spike.ui.tasks.TasksViewModel
import example.hq.spike.ui.tasks.tasksFixture
import example.hq.spike.ui.notes.notesFixture
import example.hq.spike.ui.chat.ContextRef
import example.hq.spike.ui.chat.ChatUiState
import example.hq.spike.ui.chat.ChatViewModel
import example.hq.spike.ui.chat.chatFixture
import example.hq.spike.ui.shell.HqShell
import example.hq.spike.ui.shell.LinkTarget
import example.hq.spike.ui.shell.Links
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import example.hq.spike.ui.settings.PhoneFix
import example.hq.spike.ui.settings.PhoneIntents
import example.hq.spike.ui.startup.StartingScreen
import example.hq.spike.ui.startup.StartupWords
import example.hq.spike.ui.startup.Startup
import androidx.lifecycle.ViewModel
import androidx.lifecycle.repeatOnLifecycle
import androidx.lifecycle.ViewModelProvider
import example.hq.spike.ui.firstrun.FirstRunHost
import example.hq.spike.ui.firstrun.FirstRunLogic
import example.hq.spike.ui.firstrun.FirstRunStore
import example.hq.spike.ui.firstrun.FirstRunViewModel
import example.hq.spike.ui.firstrun.Step
import example.hq.spike.ui.startup.FirstLaunch
import example.hq.spike.ui.startup.StartRules
import example.hq.spike.ui.usage.ChipTarget
import example.hq.spike.ui.usage.UsageSheet
import example.hq.spike.ui.usage.UsageSheetWords
import example.hq.spike.ui.usage.UsageViewModel
import example.hq.spike.ui.usage.balanceFixture
import example.hq.spike.ui.usage.rememberUsageDetail
import example.hq.spike.ui.usage.snapshotFixture
import example.hq.spike.ui.shell.Place
import example.hq.spike.ui.theme.HqTheme
import example.hq.spike.ui.lock.LockScreen
import example.hq.spike.data.AppLock
import example.hq.spike.data.endUnlock
import example.hq.spike.data.lockStatus

/**
 * The native shell and the launcher screen. The WebView app (MainActivity) stays as a fallback that only
 * adb opens: `adb shell am start -n example.hq.spike/.MainActivity` (never with -S: that force-stops the
 * app and hq with it). Extras for checking against the design, read only in a debuggable build:
 * `--es place notes`, `--ei badge 3`, `--es fixture empty|streaming|offline|failed`.
 * This is the launcher, so any app can start it: a link extra is read only as a place to show, like LinkActivity's.
 */
class ShellActivity : ComponentActivity() {
    private val chat: ChatViewModel by viewModels()
    private val notes: NotesViewModel by viewModels()
    private val inbox: InboxViewModel by viewModels()
    private val tasks: TasksViewModel by viewModels()
    private val work: WorkViewModel by viewModels()
    private val helpers: HelpersViewModel by viewModels()
    private val settings: SettingsViewModel by viewModels()
    private val usage: UsageViewModel by viewModels()
    private val search: SearchViewModel by viewModels()
    private val skipPermissions: example.hq.spike.ui.skippermissions.SkipPermissionsViewModel by viewModels()
    private val screenWatch: example.hq.spike.ui.screenwatch.ScreenWatchViewModel by viewModels()

    /** The lists a search matches, read when it opens; set from the composition that owns the states. */
    private var searchSources: () -> example.hq.spike.ui.search.SearchSources = { example.hq.spike.ui.search.SearchSources() }

    /** A result is open and Back should bring the search back, once. */
    private var resumeSearch by mutableStateOf(false)

    private fun openSearch(start: example.hq.spike.ui.search.SearchStart) {
        resumeSearch = false
        search.actions.onOpen(searchSources(), start)
    }

    /** Where the words go once the microphone is allowed: the cursor (or selection) the owner left in the message box. */
    private var dictateFrom = Int.MAX_VALUE
    private var dictateTo = Int.MAX_VALUE

    private val askMic = registerForActivityResult(androidx.activity.result.contract.ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) chat.actions.onDictate(dictateFrom, dictateTo) else chat.actions.onNotice(getString(R.string.chat_voice_denied))
    }

    /**
     * The composer's mic: listens and writes the words into the message box where the cursor is, on this phone with the speech model
     * (the same recogniser as the voice sheet; nothing is sent anywhere). Without the model it opens Settings > Phone assistant, where
     * the model is fetched, rather than use any recogniser that is not on the phone. Holding Home still opens the voice sheet.
     */
    private fun speakToHq(from: Int, to: Int) {
        if (!chat.canDictate()) {
            chat.actions.onNotice(getString(R.string.chat_voice_needs_model))
            settings.actions.onOpen()
            settings.actions.onPage(SettingsPage.Assistant)
            return
        }
        if (androidx.core.content.ContextCompat.checkSelfPermission(this, android.Manifest.permission.RECORD_AUDIO) == android.content.pm.PackageManager.PERMISSION_GRANTED) {
            chat.actions.onDictate(from, to)
            return
        }
        dictateFrom = from
        dictateTo = to
        example.hq.spike.voice.AssistantRole.markMicAsked(this)
        askMic.launch(android.Manifest.permission.RECORD_AUDIO)
    }

    /** Which first-run screen opens, decided in onCreate before hq starts (its first answer would mark the app as used). */
    private var firstRunStep: Step? = null
    private val firstRun: FirstRunViewModel by viewModels {
        object : ViewModelProvider.Factory {
            @Suppress("UNCHECKED_CAST")
            override fun <T : ViewModel> create(modelClass: Class<T>): T = FirstRunViewModel(application, firstRunStep) as T
        }
    }

    /** A place asked for by a tapped notification while the app is already open; the shell takes it and clears it. */
    private var requested by mutableStateOf<Place?>(null)

    private var notifFacts by mutableStateOf<NotifFactsNow?>(null)
    private var upgraderOpen by mutableStateOf(false)
    private var postReplyNotifOpen by mutableStateOf(false)
    private var connectionOpen by mutableStateOf(false)
    /** The usage sheet a tap on the usage line in the Chat head opens. */
    private var usageOpen by mutableStateOf(false)

    /** The app lock covers everything until the PIN is typed (data/AppLock.kt). */
    private var locked by mutableStateOf(false)
    private var stoppedAt: Long? = null

    /** The place the shell shows, for [example.hq.spike.ui.shell.ResumePoint] to write down when the screen leaves sight. */
    @Volatile private var lastPlace: Place = Place.Chat
    private var awayMinutes = AppLock.DEFAULT_AWAY_MINUTES
    private var lockHandler: (() -> Unit)? = null

    private fun secondFromIcon() = !isTaskRoot && intent.action == Intent.ACTION_MAIN && intent.hasCategory(Intent.CATEGORY_LAUNCHER)

    override fun onDestroy() {
        if (lockHandler != null && AppLock.onLocked === lockHandler) AppLock.onLocked = null
        super.onDestroy()
    }

    /** Asks HQ whether a PIN is set and whether this app's unlock still holds; HQ out of reach keeps what the phone remembered. */
    private fun readLock() {
        val client = HqServices.get(this).client
        lifecycleScope.launch {
            val status = runCatching { client.lockStatus() }.getOrNull() ?: return@launch
            AppLock.rememberSet(this@ShellActivity, status.set)
            awayMinutes = status.awayMinutes
            AppLock.awayMinutes = status.awayMinutes
            // The recents screen keeps a picture of the last chat; with a lock it shows nothing.
            if (android.os.Build.VERSION.SDK_INT >= 33) setRecentsScreenshotEnabled(!status.set)
            if (status.set && !status.unlocked) {
                AppLock.token = null
                locked = true
            } else if (!status.set) locked = false
        }
    }

    /** Locks now: the unlock is forgotten here and ended on HQ. */
    private fun lockNow() {
        AppLock.token?.let { t -> lifecycleScope.launch { HqServices.get(this@ShellActivity).client.endUnlock(t) } }
        AppLock.token = null
        locked = true
    }
    private var turnOnOrigin = NotifOrigin.Later

    private val askCalendarPermissions = registerForActivityResult(
        androidx.activity.result.contract.ActivityResultContracts.RequestMultiplePermissions()
    ) { results ->
        val readGranted = results[android.Manifest.permission.READ_CALENDAR] == true ||
            androidx.core.content.ContextCompat.checkSelfPermission(this, android.Manifest.permission.READ_CALENDAR) == android.content.pm.PackageManager.PERMISSION_GRANTED
        val writeGranted = results[android.Manifest.permission.WRITE_CALENDAR] == true ||
            androidx.core.content.ContextCompat.checkSelfPermission(this, android.Manifest.permission.WRITE_CALENDAR) == android.content.pm.PackageManager.PERMISSION_GRANTED
        val outcome = example.hq.spike.ui.chat.CalendarAsk.permissionOutcome(
            readGranted = readGranted,
            writeGranted = writeGranted,
            rationaleRead = shouldShowRequestPermissionRationale(android.Manifest.permission.READ_CALENDAR),
            rationaleWrite = shouldShowRequestPermissionRationale(android.Manifest.permission.WRITE_CALENDAR),
        )
        if (outcome == example.hq.spike.ui.chat.CalendarPermOutcome.PermanentlyDenied) {
            chat.actions.onNotice(getString(R.string.chat_ask_calendar_blocked))
            PhoneIntents.startFirst(this, listOf(example.hq.spike.voice.AssistantRole.appInfo(this)))
        }
    }

    /** Set while the owner is in Android's settings for a Turn on, so coming back counts a grant. */
    private var inAndroidSettings: NotifOrigin? = null

    private val askNotifications = registerForActivityResult(androidx.activity.result.contract.ActivityResultContracts.RequestPermission()) { granted ->
        // Only an activity can say whether Android would show its dialog again.
        val rationale = !granted && shouldShowRequestPermissionRationale(android.Manifest.permission.POST_NOTIFICATIONS)
        NotifAccess.answered(this, turnOnOrigin, granted, rationale)
        rereadNotifications()
    }

    private fun rereadNotifications() {
        notifFacts = NotifAccess.read(this)
        inbox.actions.onBroughtBack = { thread -> requested = Place.Chat; chat.showBroughtBack(thread) }
        inbox.actions.onServerOpen = { settings.actions.onOpen(); settings.actions.onPage(SettingsPage.Notifications) }
        settings.actions.onCodeFromPhone = { helpers.actions.onGithubOpen() }
        settings.actions.onWork = { key -> requested = if (key == example.hq.spike.ui.settings.WORK_TASKS_ROW) Place.Tasks else Place.Helpers }
        // "Open" on the star line: the Shelf is the Starred messages page in the Vault.
        chat.onOpenShelf = { requested = Place.Notes; notes.actions.onOpenStarred() }
        chat.onLocalOfferAccepted = { kind ->
            when (kind) {
                example.hq.spike.ui.chat.LocalOfferKind.Calendar -> askCalendarPermissions.launch(arrayOf(android.Manifest.permission.READ_CALENDAR, android.Manifest.permission.WRITE_CALENDAR))
                example.hq.spike.ui.chat.LocalOfferKind.Messaging -> { settings.actions.onOpen(); settings.actions.onPage(SettingsPage.Messaging) }
                example.hq.spike.ui.chat.LocalOfferKind.Assistant -> { settings.actions.onOpen(); settings.actions.onPage(SettingsPage.Assistant) }
                example.hq.spike.ui.chat.LocalOfferKind.Repo -> helpers.actions.onGithubOpen()
            }
        }
        chat.isGithubConnected = { example.hq.spike.ui.helpers.HelperWords.githubConnected(helpers.state.value.github) }
        inbox.refreshBanner()
    }

    /** The one Turn on: asks Android, or opens the page where the owner switches it on, as the phone's state requires. */
    private fun turnOnNotifications(origin: NotifOrigin) {
        turnOnOrigin = origin
        val c = packageName
        val intent = when (NotifAccess.next(NotifAccess.read(this))) {
            NotifStep.AskAndroid -> { askNotifications.launch(android.Manifest.permission.POST_NOTIFICATIONS); return }
            NotifStep.OpenApp -> Intent(android.provider.Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(android.provider.Settings.EXTRA_APP_PACKAGE, c)
            NotifStep.OpenChannel -> Intent(android.provider.Settings.ACTION_CHANNEL_NOTIFICATION_SETTINGS).putExtra(android.provider.Settings.EXTRA_APP_PACKAGE, c).putExtra(android.provider.Settings.EXTRA_CHANNEL_ID, AlertPoster.NEEDS)
            NotifStep.Done -> { rereadNotifications(); return }
        }
        inAndroidSettings = origin
        try { startActivity(intent) } catch (e: android.content.ActivityNotFoundException) { inAndroidSettings = null }
    }

    override fun onStart() {
        super.onStart()
        example.hq.spike.update.AppVisibility.visible = true
        example.hq.spike.ui.shell.PhoneClock.read(this)
        if (AppLock.wasSet(this) && AppLock.awayTooLong(stoppedAt, System.currentTimeMillis(), awayMinutes)) lockNow()
        stoppedAt = null
        AppLock.leftAt = null
        chat.returned()
    }

    override fun onStop() {
        example.hq.spike.update.AppVisibility.visible = false
        stoppedAt = System.currentTimeMillis()
        AppLock.leftAt = stoppedAt
        chat.left()
        // A turn of the screen recreates this activity and dictation carries on; leaving the app ends it.
        if (!isChangingConfigurations) {
            chat.dictationLeft()
            example.hq.spike.voice.VoiceEngines.speechReady(this).left()
        }
        example.hq.spike.ui.shell.ResumePoint.keep(this, lastPlace)
        Thread { example.hq.spike.update.Updater.leftApp(applicationContext) }.start()
        super.onStop()
    }

    override fun onResume() {
        super.onResume()
        rereadNotifications()
        chat.dictationReturned(locked)
        // The chat is in front: the speech model is loaded before a tap on the microphone asks for it.
        if (!locked && lastPlace == Place.Chat) example.hq.spike.voice.VoiceEngines.speechReady(this).want(example.hq.spike.voice.SpeechReady.AFTER_RESUME_MS)
        // Coming back to the chat by any door (the icon, a widget, Recents) answers the reply notice that was waiting.
        if (example.hq.spike.update.AppVisibility.inChat) example.hq.spike.ui.chat.clearReplyNotice(this)
        chat.checkAssistantOffer()
        Thread { example.hq.spike.update.Updater.onForeground(applicationContext) }.start()
        val origin = inAndroidSettings ?: return
        inAndroidSettings = null
        if (notifFacts?.needsOn == true) NotifAccess.grantedInSettings(this, origin)
    }

    /** The upgrader sheet: Android 13 and newer, the first open after an update, never asked and not allowed. Once only. */
    private fun decideUpgrader() {
        val f = NotifAccess.read(this)
        val info = packageManager.getPackageInfo(packageName, 0)
        @Suppress("DEPRECATION")
        val now = if (android.os.Build.VERSION.SDK_INT >= 28) info.longVersionCode.toInt() else info.versionCode
        val stored = NotifAccess.storedVersion(this).let { if (it == 0 && firstRunStep == null) 1 else it }
        upgraderOpen = NotifAccess.showUpgrader(f.sdk, stored, now, f.granted, f.asked, NotifAccess.upgraderShown(this))
        if (upgraderOpen) NotifAccess.markUpgraderShown(this)
        NotifAccess.saveVersion(this, now)
    }

    /** The web page shown in the host screen over everything, or null. */
    private var web by mutableStateOf<WebPage?>(null)
    /** Where inside [web] to start, when it is not its front: the screen just taken over. */
    private var webEntry by mutableStateOf<String?>(null)

    /** True while the app opens on another phone's HQ (`FollowFront`): at launch when a follow target is set, and when first run adds this phone to one. */
    private var followFront by mutableStateOf(false)

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        if (intent.getStringExtra(EXTRA_SHEET) == "connection") connectionOpen = true
        countNoticeTap(intent)
        takeGiftLink(intent)
        val link = linkOf(intent) ?: return
        if (toMirror(intent, link)) return
        // A Settings page is this device's own, so it comes in front of the other HQ.
        if (link.screen != null) followFront = false
        // Shared text is kept even when the pages cannot be closed: it joins the chat's draft, and nothing typed there is lost.
        val shared = example.hq.spike.capture.CaptureActivity.takeDraft()
        shared?.let(chat::addToDraft)
        if (hasUnsavedWork()) {
            chat.actions.onNotice(if (shared != null) SHARED_KEPT else UNSAVED_WORK)
            return
        }
        closePages()
        // Coming back from GitHub opens its sheet over the place the owner left, since Helpers is no longer where it lives.
        // A notice about one waiting item opens it over the screen the owner is on, not by leaving it.
        val overHere = link.place == Place.Inbox && link.id != null
        if (!link.github && !overHere) requested = link.place
        applyLink(link)
    }

    /**
     * While this device shows another's HQ, what is asked for from outside the app (home, a widget, a share) is shown there: this
     * one's own HQ has none of what those name. Settings pages and GitHub's return are this device's own. True when [link] went there.
     */
    private fun toMirror(intent: Intent, link: LinkTarget): Boolean {
        if (!intent.getBooleanExtra(LinkActivity.OUTSIDE, false) || link.github || link.screen != null) return false
        if (example.hq.spike.bridge.BridgeSupervisor.followTarget(this) == null) return false
        example.hq.spike.ui.pairing.MirrorAsk.open(example.hq.spike.ui.pairing.MirrorAsk.pathOf(link), example.hq.spike.capture.CaptureActivity.takeDraft())
        followFront = true
        return true
    }

    /** The link an intent carries (an hq:// link, from a notification, a widget or another app), or the place a debug start names. */
    private fun linkOf(intent: Intent): LinkTarget? {
        intent.getStringExtra(Links.EXTRA)?.let { return Links.parse(it) }
        return debugExtra(intent, "place")?.let { name -> Place.entries.firstOrNull { it.name.equals(name, true) } }?.let { LinkTarget(it) }
    }

    /** A note or task tapped on a page the app hosts: the page closes and the app's own screen shows it. */
    private fun openFromPage(url: String) {
        val link = Links.parse(url) ?: return
        web = null
        webEntry = null
        requested = link.place
        applyLink(link)
    }

    /** Shows what a link names, over the place it belongs to. Waiting for what is not loaded yet is the view model's job. */
    private fun applyLink(t: LinkTarget) {
        when (t.place) {
            Place.Chat -> { t.id?.let(chat::openLinked); if (t.compose) chat.focusComposer() }
            Place.Topics -> t.id?.let(chat::openLinkedTopic)
            Place.Work -> Unit
            Place.Inbox -> t.id?.let { id -> inbox.openItem(id) { requested = Place.Inbox } }
            Place.Tasks -> if (t.away) tasks.actions.onAway(true) else t.id?.let { tasks.openById(it) { } }
            Place.Notes -> { t.path?.let(notes::openNote); t.folder?.let(notes::openFolder); t.noteId?.let(notes::openNoteById); t.search?.let { openSearch(example.hq.spike.ui.search.SearchStart(it)) } }
            Place.Helpers -> if (t.github) helpers.openGithubAfterConnect() else t.id?.let { helpers.openSession(it, t.reviewDiff) }
        }
        t.web?.let { WebPage.fromSlug(it) }?.let { webEntry = null; web = it }
        t.screen?.let { name ->
            val route = example.hq.spike.ui.settings.SettingsRoutes.resolve(name) ?: return@let
            settings.actions.onOpen()
            route.stack.forEachIndexed { i, p ->
                if (i == route.stack.lastIndex && route.section != null) settings.actions.onPageSection(p, route.section)
                else settings.actions.onPage(p)
            }
        }
    }

    /** Closing the pages for a link would throw away what is being typed, and a link can come from another app. */
    private fun hasUnsavedWork(): Boolean {
        val tasksNow = tasks.state.value
        val typedInTask = tasksNow.detail?.drafts?.values?.any { it.isNotBlank() } == true
        val typedInQuickAdd = tasksNow.quick?.let { it.text.isNotBlank() || it.notes.isNotBlank() } == true
        return notes.state.value.write?.dirty == true || typedInTask || typedInQuickAdd
    }

    /** Pages and sheets open over the shell would hide the place a tapped notification asks for. */
    private fun closePages() {
        web = null
        search.actions.onClose()
        notes.closeAll()
        inbox.actions.onDetails(null)
        tasks.actions.onClose()
        tasks.actions.onQuick(null)
        helpers.actions.onClose()
        settings.close()
        chat.actions.onCloseNote()
        chat.actions.onClosePage()
    }

    private fun openCapture() {
        startActivity(Intent(this, example.hq.spike.capture.CaptureActivity::class.java))
    }

    /** "Try again": make sure the service that runs hq is up and start counting the wait from now. */
    private fun tryStartAgain() {
        val services = HqServices.get(applicationContext)
        // Called stopped while its process lives: it has hung, and starting what runs would do nothing.
        val hung = services.status.value is Connection.Stopped && HubService.hqAlive()
        services.restartWait()
        HqServices.ensureHubRunning(this)
        // The hub may be up and hq not: then it is waiting out a crash, for up to a minute.
        if (hung) HubService.restartHq() else HubService.startNow()
    }

    private fun openBatterySettings() {
        // Samsung's own page first, then the battery optimisation list and app info: what stops an app is the optimisation, not Battery Saver.
        PhoneIntents.startFirst(this, PhoneIntents.tries(this, PhoneFix.SleepingApps).take(1) + PhoneIntents.tries(this, PhoneFix.Battery))
    }

    /** Puts the two lines on the screen, the build, the mode and the end of hq's log on the clipboard, with anything token-like blanked. */
    private fun copyStartDetails() {
        val active = (java.io.File(filesDir, "mode").takeIf { it.length() <= MODE_FILE_MAX }?.readText()?.trim() ?: "") == "active"
        val log = StartupWords.cleanLog(tailOf(java.io.File(filesDir, "hq.log")))
        val build = packageManager.getPackageInfo(packageName, 0).let { "${it.versionName.orEmpty().ifBlank { "hub" }} \u00b7 build ${if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.P) it.longVersionCode else it.versionCode.toLong()}" }
        val text = StartupWords.details(build, active, StartupWords.failedLines(example.hq.spike.ui.shell.Words.of(this), HubService.lastStart(this), HubService.lastExit(this), StartRules.STILL_OPENING_S), log)
        (getSystemService(CLIPBOARD_SERVICE) as android.content.ClipboardManager).setPrimaryClip(example.hq.spike.data.Clip.of("HQ details", text))
        chat.actions.onNotice("Copied")
    }

    private fun tailOf(f: java.io.File): List<String> = try {
        java.io.RandomAccessFile(f, "r").use { r ->
            val from = (r.length() - TAIL_BYTES).coerceAtLeast(0)
            r.seek(from)
            val bytes = ByteArray((r.length() - from).toInt()).also { r.readFully(it) }
            String(bytes, Charsets.UTF_8).lines().drop(if (from > 0) 1 else 0).filter { it.isNotBlank() }
        }
    } catch (e: java.io.IOException) { emptyList() }

    /** The first-run screen to open, or null when this install is already set up. Saves Welcome at once, so a kill resumes it. */
    private fun decideFirstRun(): Step? {
        val store = FirstRunStore(this)
        val saved = store.step()
        val heard = FirstLaunch.isDone(this)
        val needsKeyLookup = !store.done() && saved == null && !heard
        val step = FirstRunLogic.decide(store.done(), saved, needsKeyLookup && KeyVault.hasModelKey(this), heard)
        if (step != null && saved == null) store.save(step)
        return step
    }

    /**
     * A code that shares model access, opened from outside the app (`PairLinkActivity`): the first-run screen shows it
     * for the person to confirm. On a phone already set up, the pairing screen says it changes nothing.
     */
    private fun takeGiftLink(intent: Intent) {
        val link = example.hq.spike.ui.pairing.PairLink.accept(intent.getStringExtra(EXTRA_GIFT)) ?: return
        intent.removeExtra(EXTRA_GIFT)
        if (firstRunStep != null && firstRun.ui.value.step != null) firstRun.offerGift(link)
        else startActivity(Intent(this, example.hq.spike.ui.pairing.PairingActivity::class.java).putExtra(example.hq.spike.ui.pairing.PairingActivity.EXTRA_LINK, link))
    }

    /** Only the app's own "HQ answered" notice carries the extra, so a shared link or a widget is never counted. */
    private fun countNoticeTap(intent: Intent) {
        if (intent.getBooleanExtra(AlertPoster.EXTRA_NOTICE_TAP, false)) example.hq.spike.measure.Counters.get(this).bump(example.hq.spike.measure.Counter.NoticeTapped)
    }

    private fun placeOf(intent: Intent): Place? = linkOf(intent)?.takeUnless { it.github }?.place

    /** The design-check extras (place, badge, fixture, balance) work only in a debuggable build: the shell is the launcher, so any app can start it with extras. */
    private fun debuggable(): Boolean = (applicationInfo.flags and android.content.pm.ApplicationInfo.FLAG_DEBUGGABLE) != 0

    private fun debugExtra(intent: Intent, name: String): String? = if (debuggable()) intent.getStringExtra(name) else null

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        web?.let { outState.putString(STATE_WEB, it.slug) }
        // Sheets the owner opened by hand, and the way back to a search, stay put when the phone turns or the app is restored.
        outState.putBoolean(STATE_RESUME_SEARCH, resumeSearch)
        outState.putBoolean(STATE_CONNECTION, connectionOpen)
        outState.putBoolean(STATE_USAGE, usageOpen)
        outState.putBoolean(STATE_UPGRADER, upgraderOpen)
        outState.putBoolean(STATE_FOLLOW_FRONT, followFront)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Opened by a notice, widget or link, a task keeps that intent, so Android answers each later tap on the icon with a
        // second shell on top of it: the whole app built again. Ending this one shows the one already there.
        if (savedInstanceState == null && secondFromIcon()) {
            finish()
            return
        }
        // Two launches in a row that never drew a frame: this one goes to the screen that saves the notes.
        if (debugExtra(intent, "fixture") == null && example.hq.spike.safe.CrashMarker.begin(filesDir)) {
            example.hq.spike.safe.SafeModeActivity.open(this)
            finish()
            return
        }
        window.decorView.post { example.hq.spike.safe.CrashMarker.drawn(filesDir) }
        // A rotation keeps the web page open; it loads again from its start.
        web = WebPage.fromSlug(savedInstanceState?.getString(STATE_WEB))
        resumeSearch = savedInstanceState?.getBoolean(STATE_RESUME_SEARCH) == true
        connectionOpen = savedInstanceState?.getBoolean(STATE_CONNECTION) == true
        usageOpen = savedInstanceState?.getBoolean(STATE_USAGE) == true
        if (debugExtra(intent, "fixture") == null) firstRunStep = decideFirstRun()
        // A phone that shows another phone's HQ opens on it. A turn of the phone keeps whichever the owner had chosen.
        followFront = if (savedInstanceState != null) savedInstanceState.getBoolean(STATE_FOLLOW_FRONT)
        else debugExtra(intent, "fixture") == null && firstRunStep == null && example.hq.spike.bridge.BridgeSupervisor.followTarget(this) != null
        HqServices.ensureHubRunning(this)
        notifFacts = NotifAccess.read(this)
        // The upgrader is asked once and marked shown when it opens, so a turn of the phone must not lose it.
        if (debugExtra(intent, "fixture") == null && savedInstanceState == null) decideUpgrader() else upgraderOpen = savedInstanceState?.getBoolean(STATE_UPGRADER) == true
        enableEdgeToEdge(
            statusBarStyle = SystemBarStyle.dark(Color.TRANSPARENT),
            navigationBarStyle = SystemBarStyle.dark(Color.TRANSPARENT),
        )
        // The first start after an update that closed the app opens where the owner was; a link, a notice tap or a rotation never does.
        val resume = if (savedInstanceState == null && debugExtra(intent, "fixture") == null && linkOf(intent) == null) example.hq.spike.ui.shell.ResumePoint.take(this) else null
        resume?.anchor?.let(chat::resumeAt)
        val start = placeOf(intent) ?: resume?.place ?: if (debugExtra(intent, "fixture")?.startsWith("n-") == true) Place.Notes else if (debugExtra(intent, "fixture")?.startsWith("i-") == true) Place.Inbox else if (debugExtra(intent, "fixture")?.startsWith("t-") == true) Place.Tasks else if (debugExtra(intent, "fixture")?.startsWith("h-") == true) Place.Helpers else Place.Chat
        val badge = if (debuggable()) intent.getIntExtra("badge", 0) else 0
        val fixtureName = debugExtra(intent, "fixture")
        // A rotation or a restore runs onCreate again with the launch intent; the link was applied the first time.
        if (savedInstanceState == null) {
            countNoticeTap(intent)
            takeGiftLink(intent)
            linkOf(intent)?.let {
                if (!toMirror(intent, it)) {
                    if (it.screen != null) followFront = false
                    applyLink(it)
                }
            }
            example.hq.spike.capture.CaptureActivity.takeDraft()?.let(chat::addToDraft)
        }
        if (fixtureName == "a-alerts") sampleAlerts()
        val notesFixture = notesFixture(fixtureName)
        val inboxFixture = inboxFixture(fixtureName)
        val tasksFixture = tasksFixture(fixtureName)
        val helpersFixture = helpersFixture(fixtureName)
        val settingsFixture = settingsFixture(fixtureName)
        val fixture = chatFixture(fixtureName) ?: (notesFixture ?: inboxFixture ?: tasksFixture ?: helpersFixture ?: settingsFixture)?.let { ChatUiState() }
        val services = HqServices.get(this)
        // Screenshots of fixtures are never locked; a real open is, when a PIN is set.
        if (fixtureName == null) {
            locked = AppLock.wasSet(this) && AppLock.token == null
            readLock()
            // HQ refused a Private chat because the unlock ended there (idle, or locked elsewhere): lock here too.
            val onLocked = { runOnUiThread { locked = true } }
            AppLock.onLocked = onLocked
            lockHandler = onLocked
        }
        inboxFixture?.let(inbox::freeze)
        tasksFixture?.let(tasks::freeze)
        helpersFixture?.let(helpers::freeze)
        settingsFixture?.let(settings::freeze)
        debugExtra(intent, "balance")?.let { usage.freeze(balanceFixture(it), example.hq.spike.ui.usage.lineFixture(it), snapshotFixture(it)) }
        if (notesFixture != null) notes.freeze(notesFixture) else fixture?.let(chat::freeze)
        setContent {
            val status by services.status.collectAsStateWithLifecycle()
            val chatState by chat.state.collectAsStateWithLifecycle()
            val notesState by notes.state.collectAsStateWithLifecycle()
            val inboxState by inbox.state.collectAsStateWithLifecycle()
            val workState by work.state.collectAsStateWithLifecycle()
            // The job opened from Work: its chat shows under that tab, and Back returns to the list.
            var workJob by rememberSaveable { mutableStateOf<String?>(null) }
            val jobOpen = workJob != null && chatState.job != null && chatState.threadId == workJob
            val tasksState by tasks.state.collectAsStateWithLifecycle()
            val helpersState by helpers.state.collectAsStateWithLifecycle()
            val settingsState by settings.state.collectAsStateWithLifecycle()
            val searchState by search.state.collectAsStateWithLifecycle()
            val skipPermissionsUi by skipPermissions.ui.collectAsStateWithLifecycle()
            val screenWatchUi by screenWatch.ui.collectAsStateWithLifecycle()
            val balance by usage.chip.collectAsStateWithLifecycle()
            val activeModel by usage.model.collectAsStateWithLifecycle()
            val usageLine by usage.line.collectAsStateWithLifecycle()
            val usageSnapshot by usage.snapshot.collectAsStateWithLifecycle()
            val usageDetail = rememberUsageDetail(usageSnapshot)
            val usageWords = example.hq.spike.ui.shell.rememberWords()
            // Spending and the AI service are two pages of Settings; the usage line, the sheet and the More menu all lead to them.
            val openSpending = { usageOpen = false; settings.actions.onOpen(); settings.actions.onPage(SettingsPage.Spending) }
            val openAiService = { usageOpen = false; settings.actions.onOpen(); settings.actions.onPage(SettingsPage.Keys) }
            // A pick made in Settings reaches the model beside "Connected" at once, not at the next minute's poll.
            LaunchedEffect(settingsState.snap.settings) { if (settingsState.snap.settings != null) usage.refresh() }
            val shown: Connection = if (fixture == null) status else Connection.Connected
            // The sheet shows what the server last said; once HQ is not reachable the usage line is gone, and so is the sheet.
            LaunchedEffect(shown is Connection.Connected) { if (shown !is Connection.Connected) usageOpen = false }
            searchSources = { example.hq.spike.ui.search.SearchSources(tasksState.tasks, chatState.chats, helpersState.cards, shown is Connection.ServerUnreachable || shown is Connection.ServerSignedOut, (notesState.recent + notesState.pinned).flatMap { it.tags }.distinct(), chatState.topics.on) }
            val startupFixture = when (fixtureName) { "x-starting" -> Startup.Starting; else -> null }
            val firstDone = remember(status) { FirstLaunch.isDone(this@ShellActivity) }
            val firstRunUi by firstRun.ui.collectAsStateWithLifecycle()
            val coverRemoval = remember { example.hq.spike.update.Updater.startCoverRemoval(this@ShellActivity) }
            val startup = startupFixture ?: if (fixture == null) StartRules.decide(status, firstDone, coverRemoval) else Startup.None
            val freeBytes by services.freeBytes.collectAsStateWithLifecycle()
            val stopped = shown as? Connection.Stopped
            LaunchedEffect(stopped != null) {
                val now = System.currentTimeMillis()
                if (stopped != null && StartRules.autoOpenOk(StartRules.lastAutoOpen(this@ShellActivity), now)) { StartRules.markAutoOpen(this@ShellActivity, now); connectionOpen = true }
            }
            LaunchedEffect(chatState.failed, connectionOpen) { if (chatState.failed || connectionOpen) services.refreshAi() }
            // A request a reply stops for reaches the chat through the socket (InboxViewModel); one more read when the reply ends.
            val replying = chatState.live != null
            // The tray: put away until something new waits, or open at one card over whatever is on screen.
            var trayHidden by remember { mutableStateOf(emptySet<String>()) }
            var trayAt by rememberSaveable { mutableStateOf<String?>(null) }
            val trayIds = example.hq.spike.ui.inbox.NeedsTray.ids(inboxState)
            val trayCovered = settingsState.open || searchState.open || web != null || notesState.top != null ||
                tasksState.detail != null || tasksState.away.open || helpersState.open != null
            LaunchedEffect(replying) { if (fixture == null && !replying) inbox.refreshNow() }
            // The quiet dot on Vault: HQ is asked now and then whether it filed something while the owner was elsewhere.
            LaunchedEffect(shown is Connection.Connected) {
                if (fixture != null || shown !is Connection.Connected) return@LaunchedEffect
                // Only while the app is on screen, and only the cheap signals call: a closed app asks HQ for nothing.
                lifecycle.repeatOnLifecycle(androidx.lifecycle.Lifecycle.State.STARTED) {
                    while (true) {
                        delay(VAULT_DOT_POLL_MS)
                        notes.actions.onPoll()
                    }
                }
            }
            val savedAt = remember(status) { StartRules.lastAnswer(this@ShellActivity).takeIf { it > 0 } }
            val uiScope = androidx.compose.runtime.rememberCoroutineScope()
            // What changed in this build (docs/WHATS_NEW.md): shown once after an update, and again from Settings, Update.
            val whatsNew = example.hq.spike.ui.shell.rememberWhatsNew(ready = fixture == null && shown is Connection.Connected && !locked)
            val atTop: (Place) -> Unit = { place ->
                if (shown !is Connection.Connected) connectionOpen = true
                else uiScope.launch {
                    when (place) {
                        Place.Notes -> notes.actions.onRefresh()
                        Place.Tasks -> tasks.refresh()
                        Place.Helpers -> helpers.refresh()
                        Place.Work -> work.refresh()
                        Place.Inbox -> inbox.refresh()
                        Place.Topics -> chat.actions.onTopicsRefresh()
                        else -> Unit
                    }
                }
            }
            // Remembered on purpose: LocalNotif is read by every screen under it, so a new object here redraws the whole app
            // for every key typed and every streamed word (RedrawScopeTest).
            val notifUi = remember(notifFacts) { notifFacts?.let { NotifUi(it, ::turnOnNotifications) } }
            var currentPlace by remember { mutableStateOf(start) }
            val topicsKept = androidx.compose.runtime.saveable.rememberSaveableStateHolder()
            val watchedSessions = chatState.sessions.sessions.map { it.id }.toSet()
            val chatResolved = resolvedOfChat(inboxState.resolved, chatState.threadId, watchedSessions)
            // An answered card leaves at once, before the list catches up, so it cannot be answered twice or sit under its own outcome.
            // ponytail: a refresh slower than RESOLVED_SHOW_MS shows the card again until it lands; the server's 409 covers a second tap.
            val answeredIds = chatResolved.map { it.card.id }.toSet()
            val chatNeeds = needsOfChat(inboxState.shownNeeds, chatState.threadId, watchedSessions).filter { it.id !in answeredIds }
            val hasChatNeeds = chatNeeds.isNotEmpty() || inboxState.kibiina != null ||
                example.hq.spike.ui.secrets.secretsOfChat(inboxState.secrets, chatState.threadId).isNotEmpty() ||
                example.hq.spike.ui.secrets.receiptsOfChat(inboxState.secretReceipts, chatState.threadId).isNotEmpty()
            // The one chat screen: the main chat on the Chat tab, a topic's own chat on the Topics screen.
            // The circles over the chat are the helpers of the Work list, so the two and the tab's count agree. A helper the chat
            // starts or loses is read at once, without waiting for the next look at Work.
            val workHelpers = workState.items.filterNot { it.job }
            LaunchedEffect(chatState.sessions.live.map { it.id }) { if (fixture == null) work.refresh() }
            val chatPlace: @androidx.compose.runtime.Composable () -> Unit = {
                CompositionLocalProvider(example.hq.spike.ui.chat.LocalWorkHelpers provides workHelpers) { ChatScreen(chatState, chat.actions, status = shown, onStartHq = ::tryStartAgain, onAiKeys = { settings.actions.onOpen(); settings.actions.onPage(SettingsPage.Keys) }, onSignIn = { settings.actions.onOpen(); settings.actions.onPage(SettingsPage.Notifications) }, needs = { ChatNeeds(chatNeeds, inboxState, inbox.actions, resolved = chatResolved, threadId = chatState.threadId) }, hasNeeds = hasChatNeeds || chatResolved.isNotEmpty(), onVoice = ::speakToHq) }
            }
            val inChat = { place: Place -> place == Place.Chat || (place == Place.Topics && chatState.topics.chat != null) || (place == Place.Work && jobOpen) }
            val blockedByOtherSlot = example.hq.spike.ui.chat.LaterAskDecider.blockedByOtherSlot(
                connected = shown is Connection.Connected,
                hasChatNeeds = hasChatNeeds,
                offered = chatState.offered?.offer,
                offerResult = chatState.offerResult,
                localOffer = chatState.localOffer,
            )
            val oldFirstRunDone = remember(firstDone) {
                val s = FirstRunStore(this@ShellActivity)
                NotifyAsk.oldFirstRunDone(s.done(), s.threeScreenFlow(), firstDone)
            }
            LaunchedEffect(chatState.replyCompletedInSession, currentPlace, notifFacts, upgraderOpen, blockedByOtherSlot, chatState.running) {
                if (NotifyAsk.shouldClose(postReplyNotifOpen, chatState.running)) {
                    postReplyNotifOpen = false
                    return@LaunchedEffect
                }
                val f = notifFacts ?: return@LaunchedEffect
                val askedBefore = f.asked || NotifAccess.postReplyAsked(this@ShellActivity)
                if (fixture == null && NotifyAsk.shouldShow(chatState.replyCompletedInSession, currentPlace == Place.Chat, askedBefore, oldFirstRunDone, f.needsOn, upgraderOpen, blockedByOtherSlot, chatState.running)) {
                    postReplyNotifOpen = true
                }
            }
            HqTheme { CompositionLocalProvider(example.hq.spike.ui.shell.LocalWhatsNew provides whatsNew.doc, example.hq.spike.ui.usage.LocalBalance provides (if (shown !is Connection.Connected) null else balance), example.hq.spike.ui.usage.LocalModel provides (if (shown !is Connection.Connected) null else activeModel), example.hq.spike.ui.usage.LocalOnBalance provides { target -> settings.actions.onOpen(); settings.actions.onPage(if (target == ChipTarget.Spending) SettingsPage.Spending else SettingsPage.Keys) }, LocalOpenWeb provides { page -> webEntry = null; web = page }, LocalNotif provides notifUi, example.hq.spike.ui.shell.LocalReselectAtTop provides atTop, example.hq.spike.ui.chat.blocks.LocalShowPicture provides chat.actions.onShowPicture) {
                LaunchedEffect(firstRunUi.openHub) { if (firstRunUi.openHub) { followFront = true; firstRun.hubOpened() } }
                if (firstRunUi.step != null) FirstRunHost(firstRunUi, firstRun.actions)
                else if (followFront || firstRunUi.openHub) example.hq.spike.ui.pairing.FollowFront(onClose = { followFront = false })
                else if (startup == Startup.Starting) StartingScreen(((status as? Connection.Starting)?.step ?: 0) + 1, (status as? Connection.Starting)?.seconds ?: 12) { openCapture() }
                else HqShell(
                    onStatus = { connectionOpen = true },
                    strip = { place ->
                        val server = shown is Connection.ServerUnreachable || shown is Connection.ServerSignedOut
                        if (!inChat(place) && (!server || place == Place.Inbox)) example.hq.spike.ui.connection.OfflineStrip(shown, savedAt, { connectionOpen = true }, ::tryStartAgain)
                        // On every place: HQ at a screen is never out of sight, and Stop is one tap away.
                        example.hq.spike.ui.screenwatch.ScreenWatchStrip(
                            screenWatchUi,
                            onToggle = screenWatch::toggle,
                            onStop = { screenWatch.stop() },
                            onTakeOver = { screenWatch.stop { id -> webEntry = example.hq.spike.ui.webhost.WebHost.screenEntry(id); web = WebPage.Screen } },
                        )
                        // A new version is said on every place, not only inside Settings.
                        example.hq.spike.ui.settings.UpdateLine(
                            settingsState,
                            onUpdate = { settings.actions.onOpen(); settings.actions.onPage(SettingsPage.Update) },
                            onConfirm = settings.actions.onConfirmInstall,
                            onNotNow = settings.actions.onUpdateNotNow,
                        )
                    },
                    startAt = start, needs = if (badge > 0) badge else inboxState.badge, awayDot = inboxState.away.isNotEmpty(),
                    usage = usageLine,
                    // A tap on the usage line opens the sheet; with nothing read yet there is no sheet, so it goes to the page the line names.
                    onUsage = { target -> if (usageDetail != null) usageOpen = true else if (target == ChipTarget.Spending) openSpending() else openAiService() },
                    onSpending = { openSpending() }, spendingHint = UsageSheetWords.menuHint(usageWords, usageDetail),
                    notesDot = notesState.dot, status = shown,
                    running = workState.items.size, topicOpen = chatState.topics.chat != null,
                    // The Chat tab is always the main chat. A second tap on Work shows the list again.
                    onGo = { to -> if (to == Place.Chat) chat.leaveTopicChat() },
                    onTab = { to, reselected -> if (to == Place.Work && reselected && jobOpen) { workJob = null; chat.actions.onBackToMain() } },
                    onSearch = { openSearch(example.hq.spike.ui.search.SearchStart()) }, onOpenSearch = ::openSearch, onSettings = settings.actions.onOpen, updateDot = settingsState.updateDot,
                    subline = { place ->
                        when {
                            place == Place.Work && !jobOpen && workState.loaded && !(workState.failed && workState.items.isEmpty()) -> workState.items.size.let { n -> if (n == 0) getString(R.string.work_nothing_running) else resources.getQuantityString(R.plurals.work_running, n, n.toString()) }
                            place == Place.Tasks && tasksState.tab == TaskTab.All -> TaskFilterWords.bar(tasksState.scoped.count { TasksLogic.open(it) })
                            // The one chat has no name to show, so the bar says which AI is answering: the model Settings and the picker name.
                            inChat(place) && shown is Connection.Connected -> activeModel?.let { example.hq.spike.ui.usage.UsageWords.barModel(it) }
                            else -> null
                        }
                    },
                    topActions = { place ->
                        if (place == Place.Helpers) example.hq.spike.ui.helpers.StopEverythingButton { helpers.actions.onStopEverythingAsk(true) }
                        if (inChat(place) && shown is Connection.Connected) example.hq.spike.ui.skippermissions.SkipPermissionsButton(skipPermissionsUi, skipPermissions::open)
                        if (place == Place.Tasks && tasksState.tab == TaskTab.All) IconButton({ tasks.actions.onFilter(true) }, Modifier.size(48.dp)) { Icon(HqIcons.Filter, "Filter", Modifier.size(24.dp), tint = if (tasksState.scope == TaskScope.Everything) Mts.Ink else Mts.BrandGreen) }
                    },
                    request = requested, onRequestHandled = { requested = null },
                    aboveBar = { place -> if (place != Place.Tasks) tasksState.line?.let { Snack(it, tasks.actions, Modifier.align(Alignment.BottomCenter).padding(bottom = 4.dp)) } },
                    tray = if (trayAt != null || inboxState.details != null || locked || (trayIds - trayHidden).isEmpty()) null else ({
                        example.hq.spike.ui.inbox.NeedsTrayStrip(
                            inboxState, inbox.actions,
                            onReview = { card -> if (card != null) inbox.actions.onDetails(card) else requested = Place.Inbox },
                            onMore = { trayAt = trayIds.firstOrNull() },
                            onHide = { trayHidden = trayIds },
                        )
                    }),
                    trayCovered = trayCovered,
                    overlay = { trayAt?.let { at -> example.hq.spike.ui.inbox.NeedsTrayPage(inboxState, inbox.actions, at, onAt = { trayAt = it }, onClose = { trayAt = null }) }; ShellOverlays(chatState, notesState, inboxState, tasksState, helpersState) { trayAt = null }; if (skipPermissionsUi.sheetOpen) example.hq.spike.ui.skippermissions.SkipPermissionsSheet(skipPermissionsUi, onTurnOn = skipPermissions::turnOn, onTurnOff = skipPermissions::turnOff, onClose = skipPermissions::close); if (!locked) example.hq.spike.ui.shell.WhatsNewPopupHost(whatsNew); if (connectionOpen) ConnectionHost(shown, freeBytes); if (usageOpen && usageDetail != null) UsageSheet(usageDetail, onSpending = { openSpending() }, onService = { openAiService() }, onClose = { usageOpen = false }); if (upgraderOpen || postReplyNotifOpen) NotifUpgraderSheet(onAllow = { upgraderOpen = false; postReplyNotifOpen = false; NotifAccess.markPostReplyAsked(this); turnOnNotifications(NotifOrigin.Later) }, onClose = { upgraderOpen = false; postReplyNotifOpen = false; NotifAccess.markPostReplyAsked(this) }); CompositionLocalProvider(example.hq.spike.ui.shell.LocalCoversBar provides true) { SettingsHost(settingsState, settings.actions, onTopicsChanged = chat::reloadOpen); SearchHost(searchState, shown); if (tasksState.away.open) AwayHost(tasksState); web?.let { page -> WebHostScreen(page, entry = webEntry.takeIf { page == WebPage.Screen || page == WebPage.Goals }, onClose = { web = null; webEntry = null }, onStartHq = ::tryStartAgain, onNotes = { web = null; webEntry = null; requested = Place.Notes }, onLink = ::openFromPage) } } },
                ) { place ->
                    currentPlace = place
                    lastPlace = place
                    // A link, an alert or a message sent from a topic's page can open a topic's chat while the Chat tab is lit. The view model is asked, as the drawn state may be one frame old.
                    if (place == Place.Chat) LaunchedEffect(chatState.topics.chat?.id) { if (chat.state.value.topics.chat != null) requested = Place.Topics }
                    // The Chat tab is the main chat, so a job opened from Work is put away when the owner gets there.
                    if (place == Place.Chat) LaunchedEffect(Unit) { workJob?.let { if (chat.state.value.threadId == it) chat.actions.onBackToMain() }; workJob = null }
                    androidx.compose.runtime.SideEffect { work.looking = place == Place.Work; helpers.looking = place == Place.Helpers }
                    val chatShown = inChat(place)
                    // Which chat it is, so an answer in a topic counts as seen only when that topic is the one on screen.
                    val shownChat = if (!chatShown) null else chatState.threadId.takeIf { chatState.topics.chat != null } ?: example.hq.spike.update.AppVisibility.MAIN_CHAT
                    LaunchedEffect(shownChat) { example.hq.spike.update.AppVisibility.shownChat = shownChat; if (chatShown) example.hq.spike.ui.chat.clearReplyNotice(this@ShellActivity) }
                    when (place) {
                        Place.Chat -> chatPlace()
                        // The list keeps its place and what was typed while a topic's chat is open, so Back returns to the same row.
                        Place.Topics -> if (chatState.topics.chat != null) chatPlace() else if (chatState.topics.opening != null) example.hq.spike.ui.chat.TopicOpening(chatState.topics.opening!!, onBack = chat::closeTopicChat) else topicsKept.SaveableStateProvider("topics") {
                            TopicsScreen(
                                chatState.topics, onOpen = { ref -> chat.showTopic(ref); if (!chatState.topics.hasChats) requested = Place.Chat },
                                onOpenHit = { hit -> if (!chat.openHit(hit)) requested = Place.Chat }, onSearch = chat.actions.onTopicsSearch,
                                onRefresh = chat.actions.onTopicsRefresh, onSettings = { settings.actions.onOpen(); settings.actions.onPage(SettingsPage.Topics) },
                            )
                        }
                        Place.Work -> if (jobOpen) WorkJob(workState.items.firstOrNull { it.job && it.id == workJob }, chatPlace) else WorkPlace(workState, chatState, onJob = { workJob = it })
                        Place.Notes -> NotesPlace(notesState)
                        Place.Inbox -> InboxPlace(inboxState)
                        Place.Tasks -> TasksPlace(tasksState)
                        Place.Helpers -> {
                            // Read on the way in: away from this page the list is read only now and then.
                            LaunchedEffect(Unit) { helpers.refresh() }
                            HelpersScreen(helpersState, helpers.actions)
                        }
                    }
                }
                if (locked) LockScreen(onUnlocked = { locked = false })
            } }
        }
    }

    private fun internetNow(): Int? {
        val cm = getSystemService(android.net.ConnectivityManager::class.java) ?: return null
        val caps = cm.getNetworkCapabilities(cm.activeNetwork ?: return null) ?: return null
        return when {
            caps.hasTransport(android.net.NetworkCapabilities.TRANSPORT_WIFI) || caps.hasTransport(android.net.NetworkCapabilities.TRANSPORT_ETHERNET) -> R.string.conn_net_wifi
            caps.hasTransport(android.net.NetworkCapabilities.TRANSPORT_CELLULAR) -> R.string.conn_net_mobile
            else -> null
        }
    }

    @androidx.compose.runtime.Composable
    private fun ConnectionHost(status: Connection, freeBytes: Long?) {
        val w = example.hq.spike.ui.shell.Words.of(this)
        val saved = StartRules.lastAnswer(this).takeIf { it > 0 }
        val facts = example.hq.spike.ui.connection.ConnectionFacts(
            freeBytes = freeBytes,
            savedAt = saved?.let { w.clock(java.time.Instant.ofEpochMilli(it)) },
            stoppedAtStep = (status as? Connection.Stopped)?.step?.plus(1),
            internet = internetNow(),
            details = StartupWords.failedLines(w, HubService.lastStart(this), HubService.lastExit(this), (status as? Connection.Stopped)?.let { (System.currentTimeMillis() - it.sinceMs) / 1000 } ?: StartRules.STILL_OPENING_S),
        )
        example.hq.spike.ui.connection.ConnectionSheet(
            status, facts,
            example.hq.spike.ui.connection.ConnectionActions(
                onStartHq = { connectionOpen = false; tryStartAgain() },
                onSaveCopy = { connectionOpen = false; example.hq.spike.safe.SafeModeActivity.open(this) },
                onAndroidSettings = { openBatterySettings() },
                onRestart = { connectionOpen = false; HubService.restartHq(); HqServices.get(applicationContext).restartWait() },
                onCopyDetails = ::copyStartDetails,
            ),
        ) { connectionOpen = false }
    }

    @androidx.compose.runtime.Composable
    private fun WorkPlace(workState: WorkUi, chatState: ChatUiState, onJob: (String) -> Unit) {
        val go = LocalGoTo.current
        LaunchedEffect(Unit) { work.refresh() }
        WorkScreen(
            workState,
            onOpen = { item ->
                if (item.job) {
                    onJob(item.id)
                    chat.actions.onOpenJob(StreamMark(item.id, item.title, if (item.waiting) StreamStatus.Waiting else StreamStatus.Running))
                } else if (item.own) {
                    // It has no session to open: the reply that asked for it shows its steps.
                    go(Place.Chat)
                } else {
                    helpers.openSession(item.id) { go(Place.Helpers) }
                }
            },
            onAnswer = { go(Place.Inbox) },
            onTopics = { go(Place.Topics) },
            newAnswers = example.hq.spike.ui.chat.TopicListRules.unreadCount(chatState.topics),
            onRetry = { lifecycleScope.launch { work.refresh() } },
            onStop = work::stop,
            onGoals = { id -> webEntry = id?.let { example.hq.spike.ui.webhost.WebHost.goalEntry(it) }; web = WebPage.Goals },
            onNewGoal = {
                // Words already typed are the owner's; they are left as they are.
                if (chatState.draft.isBlank()) chat.actions.onDraft(getString(R.string.work_goals_new_draft) + " ")
                go(Place.Chat)
            },
        )
    }

    /** The open job's chat. While it runs, what it has done so far stands where the reply would be written. */
    @androidx.compose.runtime.Composable
    private fun WorkJob(item: WorkItem?, chatPlace: @androidx.compose.runtime.Composable () -> Unit) {
        val running = item?.takeUnless { it.waiting }
        val steps: (@androidx.compose.runtime.Composable () -> Unit)? = running?.let { { JobNow(it) } }
        // Read as often as the list while a job is being watched.
        DisposableEffect(Unit) {
            work.watching = true
            onDispose { work.watching = false }
        }
        CompositionLocalProvider(LocalJobNow provides steps) { chatPlace() }
    }

    @androidx.compose.runtime.Composable
    private fun NotesPlace(notesState: NotesUi) {
        val go = LocalGoTo.current
        NotesHome(
            notesState, notes.actions, onAskHq = { go(Place.Chat); chat.addToDraft(getString(R.string.vault_ask_hq_draft) + " "); chat.focusComposer() },
            onImport = { uris -> go(Place.Chat); chat.actions.onFiles(uris); chat.addToDraft(getString(R.string.vault_import_draft)) },
        )
    }

    /** Search sits over everything but a chosen result: the screen closes first, then the note, task or chat opens in its own place. */
    @androidx.compose.runtime.Composable
    private fun AwayHost(tasksState: TasksUi) {
        example.hq.spike.ui.tasks.AwayPage(tasksState.away, tasksState.tasks, tasks.actions, onTask = { id -> tasks.actions.onAway(false); requested = Place.Tasks; tasks.openById(id) { } })
    }

    @androidx.compose.runtime.Composable
    private fun SearchHost(searchState: SearchUi, shown: Connection) {
        val go = LocalGoTo.current
        // A result hides the search but keeps it; Back from that page brings it back once.
        fun shownResult(open: () -> Unit) { search.actions.onHide(); resumeSearch = true; open() }
        androidx.activity.compose.BackHandler(enabled = resumeSearch && !searchState.open && search.canResume) {
            resumeSearch = false
            notes.closeAll(); tasks.actions.onClose(); chat.actions.onCloseNote(); chat.actions.onClosePage(); helpers.actions.onClose()
            search.resume()
        }
        if (!searchState.open) return
        SearchScreen(
            searchState, search.actions,
            SearchGoes(
                onNote = { path -> shownResult { notes.openNote(path) } },
                onTask = { t -> shownResult { go(Place.Tasks); tasks.openById(t.id) { } } },
                onChat = { c -> shownResult { go(Place.Chat); chat.actions.onOpenChat(c.id) } },
                onHelper = { h -> shownResult { go(Place.Helpers); helpers.openSession(h.id) } },
                onMessage = { m -> shownResult { go(if (chat.isTopicChat(m.threadId)) Place.Topics else Place.Chat); chat.openAt(m.threadId, m.messageId) } },
                onTopic = { t -> shownResult { go(if (chat.showTopic(t.topic)) Place.Topics else Place.Chat) } },
                onBringBack = { t -> shownResult { go(Place.Chat); chat.bringBack(t.topic) } },
                onTagTopic = { ref -> shownResult { notes.openTopic(ref) } },
                onAsk = { hits ->
                    search.actions.onHide(); resumeSearch = false
                    chat.startChatWith(hits.map { ContextRef(ContextRef.Kind.Note, it.path, it.title) })
                    go(Place.Chat)
                },
                onStartHq = { search.actions.onClose(); tryStartAgain() },
            ),
            stopped = shown is Connection.Stopped,
            scrollAt = search.scrollAt,
        )
    }

    /** Posts three sample notifications, for checking their words and buttons against the design with no hq. */
    private fun sampleAlerts() {
        fun item(id: String, title: String, body: String, actions: String, source: String? = null) = org.json.JSONObject(
            """{"id":"$id","kind":"action_needed","title":"$title","description":"$body","state":"pending","created_at":"${java.time.OffsetDateTime.now()}","metadata":{"extra":{"source_task":${if (source == null) "null" else "\"$source\""}}},"actions":[$actions]}""",
        )
        val items = linkedMapOf(
            "a1" to item("a1", "Harness session 'claude in hq-oss' is waiting for you", "Session s-1 on mac-mini is blocked on a prompt or approval:\\nDo you want to edit Chat.dc.html?\\nRead it with x", "\"approve\",\"reject\"", "session-supervisor"),
            "a2" to item("a2", "Delete 3 old backups?", "The nightly backup wants to remove the 3 oldest copies.", "\"approve\",\"reject\"", "backup-task"),
            "a3" to org.json.JSONObject("""{"id":"a3","kind":"value_item","title":"Backup finished","description":"2,860 notes saved to your Mac.","state":"pending","created_at":"${java.time.OffsetDateTime.now()}","actions":["dismiss"]}"""),
        )
        val nm = getSystemService(android.app.NotificationManager::class.java)
        AlertPoster.channels().forEach { nm.createNotificationChannel(it) }
        AlertPoster.post(this, items, items.keys.toList(), 5)
    }

    @androidx.compose.runtime.Composable
    private fun TasksPlace(tasksState: TasksUi) {
        val go = LocalGoTo.current
        TasksScreen(tasksState, tasks.actions, onHelpers = { go(Place.Helpers) })
    }

    @androidx.compose.runtime.Composable
    private fun InboxPlace(inboxState: InboxUi) {
        val go = LocalGoTo.current
        // The Inbox opens on its first screen each time, not on the history it was left in.
        example.hq.spike.ui.inbox.NeedsTabOnClose { inbox.actions.onTab(example.hq.spike.ui.inbox.InboxTab.Needs) }
        InboxScreen(
            inboxState, inbox.actions, onTakeLook = { card -> openFromInbox(card, go) },
            onSeeAllowed = {
                // The Access page sits under Safety; opening it from here puts Safety under it so Back goes up one step.
                settings.actions.onOpen()
                example.hq.spike.ui.settings.SettingsRoutes.stack("access")?.forEach(settings.actions.onPage)
            },
        )
    }

    /** "Check it" on a task waiting for review opens that task over the Inbox; any other card sends the owner to Helpers. */
    private fun openFromInbox(card: InboxCard, go: (Place) -> Unit) {
        when {
            card.kind == CardKind.TaskReview && card.taskRef != null -> tasks.openRef(card.taskRef) { go(Place.Tasks) }
            card.kind == CardKind.TaskReview -> go(Place.Tasks)
            // The helper's page lies over the Inbox, so Back returns to what was being read.
            card.sessionId != null -> helpers.openSession(card.sessionId) { go(Place.Helpers) }
            else -> go(Place.Helpers)
        }
    }

    /** What sits over the whole shell: Notes pages first (they cover the bars), then Chat's sheets and pages. */
    @androidx.compose.runtime.Composable
    private fun ShellOverlays(chatState: ChatUiState, notesState: NotesUi, inboxState: InboxUi, tasksState: TasksUi, helpersState: HelpersUi, onLeaveTray: () -> Unit) {
        val go = LocalGoTo.current
        // A question asked from a note is a message in the thread that names the note, so its card is read from there each time.
        val noteAsks = androidx.compose.runtime.remember(chatState.messages) { example.hq.spike.ui.chat.NoteAsks.cards(chatState.messages) }
        val ask = example.hq.spike.ui.notes.NoteAskHooks(noteAsks, onAsk = chat.actions.onAskNote, onOpenChat = { notes.closeAll(); go(Place.Chat) }, onOpenTurn = { id -> notes.closeAll(); go(Place.Chat); chat.openTurn(id) })
        NotesOverlays(
            notesState, notes.actions, ask,
            onTopicChat = { ref -> notes.closeAll(); go(if (chat.showTopic(ref)) Place.Topics else Place.Chat) },
            onExplainNote = { path, title -> notes.closeAll(); go(Place.Chat); chat.sendAboutNote(path, title, "Make an explainer video from the note $path.") },
        ) { items ->
            notes.closeAll()
            chat.startChatWith(items.map { (path, title) -> ContextRef(ContextRef.Kind.Note, path, title) })
            go(Place.Chat)
        }
        helpersState.followed?.let { thread ->
            LaunchedEffect(thread) {
                helpers.actions.onFollowedHandled()
                helpers.actions.onClose()
                // HQ named this chat itself, so it opens even if the list has not caught up or the chat was archived.
                chat.actions.onOpenChat(thread)
                go(Place.Chat)
            }
        }
        ChatOverlays(chatState, chat.actions, onOpenHelper = { id -> chat.actions.onCloseSessions(); helpers.openSession(id) { go(Place.Helpers) } }, underPicture = {
            inboxState.details?.let { InboxDetails(it, inboxState.answering[it.id], inboxState.offline, inbox.actions, starters = inboxState.sandboxStarters, onTopic = { ref -> inbox.actions.onDetails(null); onLeaveTray(); go(if (chat.showTopic(ref)) Place.Topics else Place.Chat) }) { card -> inbox.actions.onDetails(null); openFromInbox(card, go) } }
        }) { path -> notes.openFromChat(path) }
        SignOutAsk(inboxState, inbox.actions)
        inboxState.allowed?.let { a -> AllowedPage(a, inbox.actions) { thread -> inbox.actions.onAllowedDone(); chat.actions.onOpenChat(thread); go(Place.Chat) } }
        tasksState.detail?.let { TaskPage(it, tasksState.today, tasks.actions) }
        tasksState.quick?.let { QuickAddSheet(it, tasksState.today, tasks.actions) }
        if (tasksState.filterOpen) TaskFilterSheet(tasksState, tasks.actions)
        tasksState.briefing?.let { b ->
            BriefingPage(b, onClose = { tasks.actions.onBriefing(false) }, onRetry = { tasks.actions.onBriefing(true) }, onTask = { t -> tasks.actions.onBriefing(false); tasks.openById(t.id) { } }, onNote = { path -> tasks.actions.onBriefing(false); notes.openNote(path) })
        }
        HelperOverlays(helpersState, helpers.actions)
    }

    companion object {
        /** The running notice sets this to "connection" so a tap on a stopped HQ opens the sheet. */
        const val EXTRA_SHEET = "sheet"
        /** A model access code from [example.hq.spike.ui.pairing.PairLinkActivity]. Only ever shown for confirmation. */
        const val EXTRA_GIFT = "gift"
        const val VAULT_DOT_POLL_MS = 120_000L
        const val STATE_WEB = "web"
        const val STATE_RESUME_SEARCH = "resume_search"
        const val STATE_CONNECTION = "connection_open"
        const val STATE_USAGE = "usage_open"
        const val STATE_UPGRADER = "upgrader_open"
        const val STATE_FOLLOW_FRONT = "follow_front"
        const val MODE_FILE_MAX = 64L
        const val TAIL_BYTES = 16_384L
        const val UNSAVED_WORK = "Finish or discard what you are writing first"
        const val SHARED_KEPT = "Added to your chat message. Finish what you are writing first to open it."
    }
}
