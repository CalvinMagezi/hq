package online.agenthq.home

import android.app.KeyguardManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.graphics.Color
import android.os.Bundle
import android.view.Gravity
import android.view.WindowManager
import android.widget.Button
import android.widget.FrameLayout
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.toArgb
import androidx.core.content.ContextCompat
import androidx.core.graphics.drawable.toDrawable
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

/** Installs process-level crash recording before Android creates the home activity. */
class HomeApplication : android.app.Application() {
    internal lateinit var guard: CrashGuard
        private set

    override fun onCreate() {
        guard = HomeCrashHandler.install(this).guard
        super.onCreate()
    }
}

/** Displays the current user's home screen and crash recovery entry point. */
class HomeActivity : ComponentActivity() {
    private var home: HomeSession? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if ((application as HomeApplication).guard.needsRecovery()) {
            showRecovery()
            return
        }
        home = HomeSession(this, savedInstanceState, ::onActingStop).also { it.show() }
    }

    override fun onStart() {
        super.onStart()
        home?.start()
    }

    override fun onResume() {
        super.onResume()
        home?.updateLocked()
        home?.rankApps()
    }

    override fun onStop() {
        home?.stop()
        super.onStop()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        // Focus arrives as the lock screen leaves, which can be after home has already resumed behind it.
        if (hasFocus) home?.updateLocked()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        home?.widgets?.save(outState)
    }

    @Suppress("DEPRECATION", "OVERRIDE_DEPRECATION")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        home?.widgets?.result(requestCode, resultCode)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        // As Android's own launcher tells it: home pressed while home was already in front.
        val alreadyHome = hasWindowFocus() && intent.flags and Intent.FLAG_ACTIVITY_BROUGHT_TO_FRONT == 0
        home?.goHome(alreadyHome)
    }

    private fun onActingStop() {
        if (!stopHqActing()) showMessage(R.string.acting_stop_failed)
    }

    private fun showRecovery() {
        val frame = FrameLayout(this)
        val button = Button(this).apply {
            setText(R.string.use_usual_home)
            isAllCaps = false
            setOnClickListener {
                if (!openUsualHome()) showMessage(R.string.home_launch_failed)
            }
        }
        frame.addView(button, FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.WRAP_CONTENT,
            FrameLayout.LayoutParams.WRAP_CONTENT,
            Gravity.CENTER,
        ))
        ViewCompat.setOnApplyWindowInsetsListener(frame) { view, insets ->
            val safe = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout())
            view.setPadding(safe.left, safe.top, safe.right, safe.bottom)
            insets
        }
        setContentView(frame)
    }
}

private class HomeSession(
    private val activity: HomeActivity,
    savedState: Bundle?,
    private val onStopActing: () -> Unit,
    private val modeSource: ModeSource = ModeStore(activity.filesDir),
    private val digestSource: DigestSource = NoDigestSource,
) {
    private val repository = LauncherRepository(activity.applicationContext)
    private val wallpaper = ViewModelProvider(activity)[HomeWallpaper::class.java]
    val widgets = HomeWidgetHost(activity, repository, savedState).also { repository.validWidget = it::isValid }
    private var hqJob: Job? = null
    private val hqSource = HqStateSource(activity.applicationContext)
    // Kept while home is off screen, so coming back shows it at once and not an empty card.
    private var hqFeed by mutableStateOf(hqSource.initial())
    private var mode by mutableStateOf(modeSource.mode.value)
    private var digest by mutableStateOf<DigestState>(DigestState.Unavailable)
    private val phoneModes = PhoneModeStore(activity.filesDir)
    private var locked by mutableStateOf(true)
    private var notified by mutableStateOf(emptySet<String>())
    private var drawerOpening by mutableStateOf<DrawerOpening?>(null)
    private var returned by mutableStateOf(HomeReturn())
    private var observingLock = false
    private val lockReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) = updateLocked()
    }

    fun show() {
        // Let Android composite the wallpaper behind Home.
        activity.window.addFlags(WindowManager.LayoutParams.FLAG_SHOW_WALLPAPER)
        activity.window.setBackgroundDrawable(Color.TRANSPARENT.toDrawable())
        // A transparent scrim lets the wallpaper run behind the bars instead of a black band.
        val bars = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT)
        activity.enableEdgeToEdge(statusBarStyle = bars, navigationBarStyle = bars)
        activity.setContent {
            CompositionLocalProvider(LocalNotified provides notified) {
                val warm = remember(repository.snapshot, repository.homeStyle, repository.favourites, repository.rankedApps) {
                    iconsToWarm(repository.snapshot, repository.homeStyle, repository.favourites, repository.rankedApps)
                }
                HomeIcons(repository.iconStyle, repository.snapshot ?: repository.early, warm) {
                    HomeScreen(
                        repository, widgets, hqFeed, locked, drawerOpening, { drawerOpening = it },
                        HomeHqControls(mode, ::persistMode, digest, hqFeed.isActing(), onStopActing),
                        wallpaper,
                        returned,
                    )
                }
            }
        }
    }

    fun start() {
        widgets.start()
        repository.start()
        observeLock()
        hqJob = activity.lifecycleScope.launch {
            launch { modeSource.mode.collect { mode = it } }
            launch { digestSource.rows.collect { digest = it } }
            launch { activity.contentResolver.notifiedPackages().collect { notified = it } }
            hqSource.feeds.collect {
                hqFeed = it
                follow(it)
            }
        }
    }

    fun stop() {
        hqJob?.cancel()
        hqJob = null
        digest = DigestState.Unavailable
        locked = true
        if (observingLock) {
            activity.unregisterReceiver(lockReceiver)
            observingLock = false
        }
        repository.stop()
        widgets.stop()
    }

    /** Home takes on a meeting or focus the phone has just entered, and leaves it when the phone does. */
    private fun follow(feed: HqFeed) {
        val now = feed.state?.phoneMode?.takeIf { feed.phase == HqPhase.Live } ?: return
        val before = phoneModes.load()
        if (now == before || !phoneModes.save(now)) return
        followedMode(before, now)?.let(::persistMode)
    }

    private fun persistMode(mode: Mode) {
        if (!modeSource.save(mode)) activity.showMessage(R.string.mode_save_failed)
    }

    /** The home button: search closes, and home goes back to its first page. */
    fun goHome(alreadyHome: Boolean) {
        drawerOpening = null
        returned = HomeReturn(returned.times + 1, alreadyHome)
    }

    fun rankApps() = repository.rankApps()

    fun updateLocked() {
        locked = activity.getSystemService(KeyguardManager::class.java)?.isKeyguardLocked ?: true
    }

    private fun observeLock() {
        val filter = IntentFilter().apply {
            addAction(Intent.ACTION_SCREEN_OFF)
            addAction(Intent.ACTION_SCREEN_ON)
            addAction(Intent.ACTION_USER_PRESENT)
        }
        // Exported, because "the phone was unlocked" comes from the system's lock screen app, which a private receiver never
        // hears. All three are broadcasts only Android may send.
        ContextCompat.registerReceiver(activity, lockReceiver, filter, ContextCompat.RECEIVER_EXPORTED)
        observingLock = true
        updateLocked()
    }
}

internal fun Context.showMessage(message: Int) {
    Toast.makeText(this, message, Toast.LENGTH_SHORT).show()
}
