package online.agenthq.home

import android.app.KeyguardManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.Bundle
import android.view.Gravity
import android.widget.Button
import android.widget.FrameLayout
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.toArgb
import androidx.core.content.ContextCompat
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

/** Installs process-level crash recording before Android creates the home activity. */
class HomeApplication : android.app.Application() {
    internal lateinit var guard: CrashGuard
        private set

    override fun onCreate() {
        guard = HomeCrashHandler.install(filesDir)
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
        home = HomeSession(this).also { it.show() }
    }

    override fun onStart() {
        super.onStart()
        home?.start()
    }

    override fun onResume() {
        super.onResume()
        home?.updateLocked()
    }

    override fun onStop() {
        home?.stop()
        super.onStop()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        home?.closeDrawer()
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

private class HomeSession(private val activity: HomeActivity) {
    private val repository = LauncherRepository(activity.applicationContext)
    private var hqJob: Job? = null
    private var hqState by mutableStateOf<HqState?>(null)
    private var locked by mutableStateOf(true)
    private var drawerOpen by mutableStateOf(false)
    private var observingLock = false
    private val lockReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) = updateLocked()
    }

    fun show() {
        val bars = SystemBarStyle.dark(Tokens.Ground.toArgb())
        activity.enableEdgeToEdge(statusBarStyle = bars, navigationBarStyle = bars)
        activity.setContent {
            HomeScreen(repository.snapshot, hqState, locked, drawerOpen, { drawerOpen = it }, ::launchApp)
        }
    }

    fun start() {
        repository.start()
        observeLock()
        hqJob = activity.lifecycleScope.launch {
            HqStateSource(activity.applicationContext).states.collect { hqState = it }
        }
    }

    fun stop() {
        hqJob?.cancel()
        hqJob = null
        hqState = null
        locked = true
        if (observingLock) {
            activity.unregisterReceiver(lockReceiver)
            observingLock = false
        }
        repository.stop()
    }

    fun closeDrawer() {
        drawerOpen = false
    }

    fun updateLocked() {
        locked = activity.getSystemService(KeyguardManager::class.java)?.isKeyguardLocked ?: true
    }

    private fun observeLock() {
        val filter = IntentFilter().apply {
            addAction(Intent.ACTION_SCREEN_OFF)
            addAction(Intent.ACTION_SCREEN_ON)
            addAction(Intent.ACTION_USER_PRESENT)
        }
        ContextCompat.registerReceiver(activity, lockReceiver, filter, ContextCompat.RECEIVER_NOT_EXPORTED)
        observingLock = true
        updateLocked()
    }

    private fun launchApp(app: LaunchableApp) {
        if (!repository.launch(app)) activity.showMessage(R.string.app_launch_failed)
    }
}

private fun HomeActivity.showMessage(message: Int) {
    Toast.makeText(this, message, Toast.LENGTH_SHORT).show()
}
