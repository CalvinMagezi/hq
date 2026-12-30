package online.agenthq.keys

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Bundle
import android.os.SystemClock
import android.provider.Settings
import android.view.inputmethod.InputMethodManager
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.LocalIndication
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.sp
import java.util.Locale

class KeysSettingsActivity : ComponentActivity() {
    private var setup by mutableStateOf(Setup())
    private var micAskedAt = 0L

    private val micAnswer = registerForActivityResult(ActivityResultContracts.RequestPermission()) { allowed ->
        setup = readSetup()
        // After two refusals Android answers no at once and shows nothing, so a tap would seem to do nothing.
        if (!allowed && SystemClock.uptimeMillis() - micAskedAt < SHOWED_NOTHING_MS) {
            startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", packageName, null)))
        }
    }

    private fun askForMic() {
        micAskedAt = SystemClock.uptimeMillis()
        micAnswer.launch(Manifest.permission.RECORD_AUDIO)
    }

    // Also runs when Android's keyboard picker closes, which never takes this screen away.
    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) setup = readSetup()
    }

    private fun readSetup() = Setup(
        enabled = getSystemService(InputMethodManager::class.java).enabledInputMethodList.any { it.packageName == packageName },
        chosen = Settings.Secure.getString(contentResolver, Settings.Secure.DEFAULT_INPUT_METHOD)?.startsWith("$packageName/") == true,
        mic = checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED,
        timing = KeyTimings.summary(),
    )

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // The mic key opens this screen when it may not listen yet.
        if (savedInstanceState == null && intent.getBooleanExtra(ASK_MIC, false)) askForMic()
        val bars = SystemBarStyle.dark(Tokens.Ground.toArgb())
        enableEdgeToEdge(statusBarStyle = bars, navigationBarStyle = bars)
        setContent {
            CompositionLocalProvider(LocalIndication provides PressWash) {
                Column(
                    modifier = Modifier.fillMaxSize().background(Tokens.Ground).safeDrawingPadding()
                        .wrapContentWidth().widthIn(max = Tokens.ReadingWidth).verticalScroll(rememberScrollState()).padding(Tokens.Inset),
                    verticalArrangement = Arrangement.spacedBy(Tokens.Gap),
                ) {
                    BasicText(stringResource(R.string.app_name), style = TextStyle(color = Tokens.Ink, fontSize = 28.sp))
                    SetupStep(R.string.enable_keyboard, if (setup.enabled) R.string.enable_done else R.string.enable_help) {
                        startActivity(Intent(Settings.ACTION_INPUT_METHOD_SETTINGS))
                    }
                    SetupStep(R.string.select_keyboard, if (setup.chosen) R.string.select_done else R.string.select_help) {
                        getSystemService(InputMethodManager::class.java).showInputMethodPicker()
                    }
                    SetupStep(R.string.allow_mic, if (setup.mic) R.string.allow_mic_done else R.string.allow_mic_help) {
                        if (!setup.mic) askForMic()
                    }
                    ForgetStep { PersonalStore.forget(this@KeysSettingsActivity) }
                    TypingSpeed(setup.timing)
                }
            }
        }
    }

    /** How far setting up has come, and the speed so far, as of when this screen was last in front. */
    private data class Setup(
        val enabled: Boolean = false,
        val chosen: Boolean = false,
        val mic: Boolean = false,
        val timing: KeyTimings.Summary? = null,
    )

    internal companion object {
        const val ASK_MIC = "ask_mic"
        private const val SHOWED_NOTHING_MS = 400L
    }
}

/** What was learned cannot be brought back, so one stray tap does not erase it. */
@Composable
private fun ForgetStep(forget: () -> Unit) {
    var asked by remember { mutableStateOf(false) }
    var done by remember { mutableStateOf(false) }
    val details = if (done) R.string.forgotten else if (asked) R.string.forget_sure else R.string.forget_help
    SetupStep(R.string.forget, details) {
        if (asked) forget()
        done = asked
        asked = !asked
    }
}

@Composable
private fun TypingSpeed(timing: KeyTimings.Summary?) {
    val text = if (timing == null) {
        stringResource(R.string.speed_none)
    } else {
        stringResource(R.string.speed_some, timing.count, millis(timing.medianMicros), millis(timing.slowMicros))
    }
    Column(Modifier.fillMaxWidth().padding(Tokens.Inset), verticalArrangement = Arrangement.spacedBy(Tokens.Gap)) {
        BasicText(stringResource(R.string.speed), style = TextStyle(color = Tokens.Ink, fontSize = 18.sp))
        BasicText(text, style = TextStyle(color = Tokens.Muted, fontSize = 16.sp))
    }
}

private fun millis(micros: Long) = String.format(Locale.US, "%.1f", micros / 1000.0)

@Composable
private fun SetupStep(title: Int, details: Int, activate: () -> Unit) {
    Column(
        modifier = Modifier.fillMaxWidth().heightIn(min = Tokens.TouchTarget)
            .clip(RoundedCornerShape(Tokens.SmallRadius)).background(Tokens.Panel)
            .clickable(role = Role.Button, onClick = activate).padding(Tokens.Inset),
        verticalArrangement = Arrangement.spacedBy(Tokens.Gap),
    ) {
        BasicText(stringResource(title), style = TextStyle(color = Tokens.BrandBlue, fontSize = 18.sp))
        BasicText(stringResource(details), style = TextStyle(color = Tokens.Muted, fontSize = 16.sp))
    }
}
