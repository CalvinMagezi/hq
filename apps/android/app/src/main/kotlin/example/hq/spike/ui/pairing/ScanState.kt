package example.hq.spike.ui.pairing

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.LifecycleResumeEffect

/**
 * What a screen that scans an HQ code needs to know: whether the camera is allowed, whether it started, and whether it has
 * read nothing for a while. The Pair a device screen and the first-run join screen both draw from it, so they say the same
 * thing in the same cases ([ScanCues] decides which).
 */
@Stable
class ScanState {
    var granted by mutableStateOf(false)
    var asked by mutableStateOf(false)
    var cameraFailed by mutableStateOf(false)
    /** Bumped by [tryAgain]: the scanner is built again, which binds the camera again. */
    var attempt by mutableIntStateOf(0)
    var reads by mutableIntStateOf(0)
    var waitedLong by mutableStateOf(false)

    val cue: ScanCue get() = ScanCues.of(granted, asked, cameraFailed, waitedLong)

    fun tryAgain() {
        cameraFailed = false
        attempt += 1
    }
}

private fun cameraAllowed(context: Context) = ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED

/** Asks for the camera on opening, notices a return from the phone's settings, and times a scan that reads nothing. */
@Composable
fun rememberScanState(): ScanState {
    val context = LocalContext.current
    val state = remember { ScanState().also { it.granted = cameraAllowed(context) } }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { state.granted = it; state.asked = true }
    LaunchedEffect(Unit) { if (!state.granted) ask.launch(Manifest.permission.CAMERA) }
    // Back from the phone's settings with the camera allowed: the scanner starts without another tap.
    LifecycleResumeEffect(Unit) { state.granted = cameraAllowed(context); onPauseOrDispose { } }
    LaunchedEffect(state.granted, state.attempt, state.reads) {
        state.waitedLong = false
        if (state.granted && !state.cameraFailed) {
            kotlinx.coroutines.delay(ScanCues.SLOW_AFTER_MS)
            state.waitedLong = true
        }
    }
    return state
}

/** The phone's own page for this app, where the camera can be allowed after it was refused. */
fun openCameraSettings(context: Context) {
    context.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, android.net.Uri.fromParts("package", context.packageName, null)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
}
