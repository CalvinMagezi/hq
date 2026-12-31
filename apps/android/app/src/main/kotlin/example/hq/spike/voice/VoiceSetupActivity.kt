package example.hq.spike.voice

import android.Manifest
import android.content.ActivityNotFoundException
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.HqServices
import example.hq.spike.download.DlState
import example.hq.spike.download.Downloads
import example.hq.spike.download.perform
import example.hq.spike.ui.download.DownloadDialogs
import example.hq.spike.ui.download.DownloadRow
import example.hq.spike.ui.pairing.PillButton
import example.hq.spike.ui.theme.HqTheme
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import example.hq.spike.ui.theme.sideSafe
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * The one screen that gets this device ready for voice typing: the speech model and the microphone. HQ Keys opens it when a tap on
 * its mic finds either missing, so nobody has to know where in Settings they live, and it works the same on a device that shows
 * another device's HQ. Other apps may open it: nothing is downloaded or allowed without a tap here.
 */
class VoiceSetupActivity : ComponentActivity() {
    /** Null while the device is being looked at. */
    private val ready = mutableStateOf<Boolean?>(null)
    private val opening = mutableStateOf(false)
    private val failed = mutableStateOf(false)
    private val mic = mutableStateOf(true)

    private val askMic = registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        mic.value = granted
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge(statusBarStyle = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT), navigationBarStyle = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT))
        HqServices.ensureHubRunning(this)
        val models = VoiceModels(applicationContext)
        setContent {
            HqTheme {
                val downloads by Downloads.states.collectAsState()
                val item = remember { models.item() }
                val state = downloads[item.id] ?: DlState.Ready
                // Once the checked file is here it is put in place, which takes a while on a small device.
                LaunchedEffect(state is DlState.Done) {
                    ready.value = withContext(Dispatchers.IO) {
                        if (!models.ready() && models.arrived()) {
                            opening.value = true
                            failed.value = !models.finish()
                            opening.value = false
                        }
                        models.ready()
                    }
                }
                Column(
                    Modifier.fillMaxSize().background(Mts.Surface000).statusBarsPadding().navigationBarsPadding().sideSafe()
                        .verticalScroll(rememberScrollState()).padding(vertical = 24.dp).wrapContentWidth().widthIn(max = 560.dp),
                    verticalArrangement = Arrangement.spacedBy(16.dp),
                ) {
                    val words = Modifier.padding(horizontal = 24.dp)
                    Text(stringResource(R.string.voice_setup_title), words.semantics { heading() }, style = HqType.H2, color = Mts.Ink)
                    Text(stringResource(R.string.voice_setup_body), words, style = HqType.Body, color = Mts.InkMuted)
                    if (ready.value == false) {
                        if (failed.value) Text(stringResource(R.string.speech_unpack_failed), words, style = HqType.BodySm, color = Mts.Amber)
                        if (opening.value) {
                            Text(stringResource(R.string.voice_setup_opening), words.semantics { liveRegion = LiveRegionMode.Polite }, style = HqType.Body, color = Mts.Ink)
                        } else {
                            DownloadRow(item, state, { op -> Downloads.engine(this@VoiceSetupActivity, item).perform(op) }, Modifier.padding(horizontal = 8.dp))
                            DownloadDialogs(item, state) { Downloads.get(item.id) }
                        }
                    }
                    if (!mic.value) Column(words.fillMaxWidth()) { PillButton(stringResource(R.string.voice_setup_mic), primary = ready.value == true, onClick = ::allowMic) }
                    if (ready.value == true && mic.value) {
                        Text(stringResource(R.string.voice_setup_ready), words.semantics { liveRegion = LiveRegionMode.Polite }, style = HqType.BodyBold, color = Mts.Ink)
                        Column(words.fillMaxWidth()) { PillButton(stringResource(R.string.voice_setup_done), onClick = ::finish) }
                    }
                }
            }
        }
    }

    override fun onResume() {
        super.onResume()
        mic.value = AssistantRole.micAllowed(this)
    }

    /** Asks, or, once Android no longer shows the question, opens the app's page where the switch is. */
    private fun allowMic() {
        if (AssistantRole.micAsked(this) && !shouldShowRequestPermissionRationale(Manifest.permission.RECORD_AUDIO)) {
            try {
                startActivity(AssistantRole.appInfo(this))
            } catch (_: ActivityNotFoundException) {
                // Android has no such page here; the keyboard says what is missing.
            }
            return
        }
        AssistantRole.markMicAsked(this)
        askMic.launch(Manifest.permission.RECORD_AUDIO)
    }
}
