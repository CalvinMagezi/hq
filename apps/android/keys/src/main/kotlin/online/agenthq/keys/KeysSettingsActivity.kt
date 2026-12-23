package online.agenthq.keys

import android.Manifest
import android.content.Intent
import android.os.Bundle
import android.provider.Settings
import android.view.inputmethod.InputMethodManager
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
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
    private fun askForMic() = requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), 1)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // The mic key opens this screen when it may not listen yet.
        if (savedInstanceState == null && intent.getBooleanExtra(ASK_MIC, false)) askForMic()
        val bars = SystemBarStyle.dark(Tokens.Ground.toArgb())
        enableEdgeToEdge(statusBarStyle = bars, navigationBarStyle = bars)
        setContent {
            Column(
                modifier = Modifier.fillMaxSize().background(Tokens.Ground).safeDrawingPadding()
                    .verticalScroll(rememberScrollState()).padding(Tokens.Inset),
                verticalArrangement = Arrangement.spacedBy(Tokens.Gap),
            ) {
                BasicText(stringResource(R.string.app_name), style = TextStyle(color = Tokens.Ink, fontSize = 28.sp))
                SetupStep(R.string.enable_keyboard, R.string.enable_help) {
                    startActivity(Intent(Settings.ACTION_INPUT_METHOD_SETTINGS))
                }
                SetupStep(R.string.select_keyboard, R.string.select_help) {
                    getSystemService(InputMethodManager::class.java).showInputMethodPicker()
                }
                SetupStep(R.string.allow_mic, R.string.allow_mic_help, ::askForMic)
                var cleared by remember { mutableStateOf(false) }
                SetupStep(R.string.forget, if (cleared) R.string.forgotten else R.string.forget_help) {
                    PersonalStore.forget(this@KeysSettingsActivity)
                    cleared = true
                }
                TypingSpeed()
            }
        }
    }

    internal companion object {
        const val ASK_MIC = "ask_mic"
    }
}

@Composable
private fun TypingSpeed() {
    val timing = KeyTimings.summary()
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
