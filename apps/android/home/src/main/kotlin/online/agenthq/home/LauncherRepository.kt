package online.agenthq.home

import android.content.Context
import android.content.Intent
import android.content.pm.LauncherActivityInfo
import android.content.pm.LauncherApps
import android.content.pm.LauncherApps.ShortcutQuery
import android.content.pm.LauncherApps.ShortcutQuery.FLAG_MATCH_DYNAMIC
import android.content.pm.LauncherApps.ShortcutQuery.FLAG_MATCH_MANIFEST
import android.content.pm.LauncherApps.ShortcutQuery.FLAG_MATCH_PINNED
import android.content.pm.PackageManager
import android.content.pm.ShortcutInfo
import android.os.Handler
import android.os.Looper
import android.os.Process
import android.os.UserHandle
import android.provider.MediaStore
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.net.toUri
import java.io.File
import java.text.Collator
import java.time.ZoneId
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors

private const val MAX_SHORTCUTS = 4

internal data class LaunchableApp(val info: LauncherActivityInfo, val label: String) {
    val id: String = info.componentName.flattenToString()
    val packageName: String = info.componentName.packageName
    val search = SearchLabel(label)
}

internal data class LauncherSnapshot(
    val apps: List<LaunchableApp>,
    val layout: HomeLayout,
    /** Which of HQ's own drawings stand for which app. */
    val glyphs: Map<String, HqGlyph> = emptyMap(),
) {
    val byId = apps.associateBy(LaunchableApp::id)
}

/** One thread for the app list and the launch log, shared by every home screen this process shows. */
private val homeWorker: ExecutorService = Executors.newSingleThreadExecutor { Thread(it, "home-apps").apply { isDaemon = true } }

/**
 * What the home screen lists and how it is laid out. Asking Android for every app and its label takes a while on a
 * full phone, so that happens on [worker] and only the finished list reaches the main thread, which owns the rest.
 */
internal class LauncherRepository(private val context: Context, private val worker: ExecutorService = homeWorker) {
    private val launcher = context.getSystemService(LauncherApps::class.java)
    private val user = Process.myUserHandle()
    private val store = LayoutStore(File(context.filesDir, "home-layout.json"))
    private val iconStyleStore = IconStyleStore(context.filesDir)
    private val homeStyleStore = HomeStyleStore(context.filesDir)
    private val todayWidgetStore = TodayWidgetStore(context.filesDir)
    private val favouritesStore = HomeFavouritesStore(context.filesDir)
    var iconStyle by mutableStateOf(iconStyleStore.load())
        private set

    private var layout = store.read()
    private var persisted = layout
    var homeStyle by mutableStateOf(homeStyleStore.load(hasSavedLayout = layout != null))
        private set
    var todayWidgets by mutableStateOf(todayWidgetStore.load())
        private set
    var favourites by mutableStateOf(favouritesStore.load())
        private set
    private val launchLogStore = LaunchLogStore(context.filesDir)
    private var launchLog = launchLogStore.load()
    /** Ranked when home comes on screen, so the row never moves while it is being looked at. */
    var rankedApps by mutableStateOf(emptyList<String>())
        private set

    private val handler = Handler(Looper.getMainLooper())

    var snapshot by mutableStateOf<LauncherSnapshot?>(null)
        private set

    /** HQ and the favourites, read ahead of the whole list so a home just started has its dock at once. */
    var early by mutableStateOf<LauncherSnapshot?>(null)
        private set
    @Volatile private var listed = false

    /** Loaded apps by component and install path, which changes on every update of the app. Only [worker] touches it. */
    private var known = HashMap<String, LaunchableApp>()

    /** The newest refresh asked for. An older one still under way is dropped. */
    @Volatile private var asked = 0

    private val callback = object : LauncherApps.Callback() {
        override fun onPackageAdded(packageName: String, user: UserHandle) = changed(user, packageName)
        override fun onPackageRemoved(packageName: String, user: UserHandle) = changed(user, packageName)
        override fun onPackageChanged(packageName: String, user: UserHandle) = changed(user, packageName)
        override fun onPackagesAvailable(names: Array<out String>, user: UserHandle, replacing: Boolean) =
            changed(user, *names)

        override fun onPackagesUnavailable(names: Array<out String>, user: UserHandle, replacing: Boolean) {
            if (!replacing) changed(user, *names)
        }
    }

    fun start() {
        runCatching { launcher.registerCallback(callback, handler) }
        refresh()
    }

    fun stop() {
        launcher.unregisterCallback(callback)
    }

    private fun changed(changedUser: UserHandle, vararg packages: String) {
        if (changedUser != user) return
        // A label or icon can change without a new install, so these are loaded again.
        worker.execute { known.values.removeAll { it.packageName in packages } }
        refresh()
    }

    var validWidget: (HomeWidgetPlacement) -> Boolean = { true }

    fun storedWidgetIds(): Set<Int>? = persisted?.widgets?.map { it.appWidgetId }?.toSet()

    fun refresh() {
        val turn = ++asked
        if (!listed && early == null) worker.execute { loadEarly() }
        worker.execute {
            if (turn != asked) return@execute
            val apps = load() ?: return@execute
            val glyphs = resolveHqGlyphs(context.packageManager)
            handler.post { if (turn == asked) show(apps, glyphs) }
        }
    }

    /** A few apps' worth of Android's time, against seconds for every app on a full phone. The full list replaces it. */
    private fun loadEarly() {
        if (listed) return
        val wanted = favourites.ids.toHashSet()
        val packages = listOf(HQ_PACKAGE) + wanted.map { it.substringBefore('/') }
        val apps = packages.distinct()
            .flatMap { runCatching { launcher.getActivityList(it, user) }.getOrNull().orEmpty() }
            .filter { it.componentName.packageName == HQ_PACKAGE || it.componentName.flattenToString() in wanted }
            .map { LaunchableApp(it, label(it)) }
        if (apps.isEmpty()) return
        val dock = LauncherSnapshot(apps, HomeLayout.firstRun(emptyList(), emptyList()), resolveHqGlyphs(context.packageManager))
        handler.post { if (snapshot == null) early = dock }
    }

    private fun load(): List<LaunchableApp>? {
        // No phone has no apps. An empty answer is Android not being ready, and would empty the home screen for good.
        val activities = runCatching { launcher.getActivityList(null, user) }.getOrNull()?.ifEmpty { null } ?: return null
        val collator = Collator.getInstance(context.resources.configuration.locales[0])
        val seen = HashMap<String, LaunchableApp>()
        val loaded = activities.asSequence()
            .filter { it.componentName.packageName != context.packageName }
            .map { info ->
                val key = info.componentName.flattenToString() + '\n' + info.applicationInfo.sourceDir
                (known[key] ?: LaunchableApp(info, label(info))).also { seen[key] = it }
            }
            .distinctBy(LaunchableApp::id)
            .sortedWith(compareBy<LaunchableApp, String>(collator, LaunchableApp::label).thenBy { it.id })
            .toList()
        known = seen
        return loaded
    }

    private fun show(loaded: List<LaunchableApp>, glyphs: Map<String, HqGlyph>) {
        // The same list object when nothing changed, so nothing is drawn again.
        val apps = snapshot?.apps?.takeIf { sameObjects(it, loaded) } ?: loaded

        val ids = apps.map(LaunchableApp::id)
        val updated = layout?.reconcile(ids, validWidget) ?: HomeLayout.firstRun(ids, dockCandidates(apps))
        layout = updated
        persistLayout(updated)
        val current = snapshot
        if (current == null || current.apps !== apps || current.layout != updated || current.glyphs != glyphs) {
            snapshot = LauncherSnapshot(apps, updated, glyphs)
        }
        listed = true
        early = null
        val ready = waiting.toList()
        waiting.clear()
        ready.forEach { it() }
    }

    private val waiting = ArrayList<() -> Unit>()

    /** Runs [action] once the apps and the layout are here, at once when they already are. */
    fun whenReady(action: () -> Unit) {
        if (snapshot != null) action() else waiting += action
    }

    private fun label(info: LauncherActivityInfo): String =
        runCatching { info.label.toString() }.getOrDefault(info.componentName.packageName)

    private fun sameObjects(one: List<LaunchableApp>, other: List<LaunchableApp>): Boolean =
        one.size == other.size && one.indices.all { one[it] === other[it] }

    fun cycleIconStyle(): Boolean {
        val styles = IconStyle.entries
        val next = styles[(iconStyle.ordinal + 1) % styles.size]
        if (!iconStyleStore.save(next)) return false
        iconStyle = next
        return true
    }

    fun setHomeStyle(style: HomeStyle): Boolean {
        if (!homeStyleStore.save(style)) return false
        homeStyle = style
        return true
    }

    fun toggleTodayWidget(widget: TodayWidget): Boolean {
        val next = todayWidgets.toggle(widget)
        if (!todayWidgetStore.save(next)) return false
        todayWidgets = next
        // Turning the row off also forgets what it was built from.
        if (!next.shows(TodayWidget.Suggested)) {
            launchLog = LaunchLog()
            worker.execute { launchLogStore.clear() }
        }
        rankApps()
        return true
    }

    fun toggleFavourite(app: LaunchableApp): Boolean = saveFavourites(favourites.toggle(app.id))

    fun moveFavourite(id: String, target: String): Boolean = saveFavourites(favourites.move(id, target))

    private fun saveFavourites(next: HomeFavourites): Boolean {
        if (!favouritesStore.save(next)) return false
        favourites = next
        return true
    }

    fun rankApps() {
        rankedApps = launchLog.rank(System.currentTimeMillis(), ZoneId.systemDefault())
    }

    fun launch(app: LaunchableApp): Boolean {
        val started = runCatching {
            launcher.startMainActivity(app.info.componentName, user, null, null)
        }.isSuccess
        if (started) remember(app)
        return started
    }

    private fun remember(app: LaunchableApp) {
        if (!todayWidgets.shows(TodayWidget.Suggested)) return
        val next = launchLog.record(app.id, System.currentTimeMillis())
        if (next === launchLog) return
        launchLog = next
        // The app being opened should not wait for this.
        worker.execute { launchLogStore.save(next) }
    }

    fun updateLayout(change: (LauncherSnapshot) -> HomeLayout): Boolean {
        val current = snapshot ?: return false
        val updated = change(current)
        if (!persistLayout(updated)) return false
        layout = updated
        snapshot = current.copy(layout = updated)
        return true
    }

    private fun persistLayout(updated: HomeLayout): Boolean {
        if (updated == persisted) return true
        // Record the fresh-install default before creating a file the next start would treat as Classic.
        if (persisted == null && homeStyle == HomeStyle.Minimal && !homeStyleStore.save(homeStyle)) return false
        if (!store.write(updated)) return false
        persisted = updated
        return true
    }

    fun shortcuts(app: LaunchableApp): List<ShortcutInfo> = runCatching {
        val query = ShortcutQuery().setPackage(app.packageName)
            .setQueryFlags(FLAG_MATCH_MANIFEST or FLAG_MATCH_DYNAMIC or FLAG_MATCH_PINNED)
        launcher.getShortcuts(query, user).orEmpty()
            .filter { it.isEnabled && (it.activity == app.info.componentName || it.activity == null) }
            .take(MAX_SHORTCUTS)
    }.getOrDefault(emptyList())

    fun launchShortcut(shortcut: ShortcutInfo): Boolean = runCatching {
        launcher.startShortcut(shortcut, null, null)
    }.isSuccess

    fun appInfo(app: LaunchableApp): Boolean = runCatching {
        launcher.startAppDetailsActivity(app.info.componentName, user, null, null)
    }.isSuccess

    private fun dockCandidates(apps: List<LaunchableApp>): List<List<String>> {
        val hqApps = apps.filter { it.packageName == HQ_PACKAGE }
        val commonIntents = listOf(
            Intent(Intent.ACTION_DIAL),
            Intent(Intent.ACTION_SENDTO, "smsto:".toUri()),
            Intent(MediaStore.INTENT_ACTION_STILL_IMAGE_CAMERA),
            Intent(Intent.ACTION_VIEW, "https://example.invalid".toUri()).addCategory(Intent.CATEGORY_BROWSABLE),
        )
        val common = commonIntents.map { intent ->
            val candidates = apps.filter { it.packageName != HQ_PACKAGE }
            matchingApps(intent, candidates)
        }
        return common + listOf(hqApps.map(LaunchableApp::id))
    }

    private fun matchingApps(intent: Intent, apps: List<LaunchableApp>): List<String> = runCatching {
        val manager = context.packageManager
        val preferred = manager.resolveActivity(intent, PackageManager.MATCH_DEFAULT_ONLY)
        val matches = listOfNotNull(preferred) + manager.queryIntentActivities(intent, PackageManager.MATCH_DEFAULT_ONLY)
        val packages = matches.map { it.activityInfo.packageName }.distinct()
        packages.flatMap { pkg -> apps.filter { it.packageName == pkg }.map(LaunchableApp::id) }
    }.getOrDefault(emptyList())
}
