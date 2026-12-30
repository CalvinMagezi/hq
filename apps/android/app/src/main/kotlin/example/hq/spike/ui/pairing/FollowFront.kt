package example.hq.spike.ui.pairing

import android.app.Activity
import android.content.ContextWrapper
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import example.hq.spike.bridge.BridgeSupervisor
import example.hq.spike.bridge.FollowState
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import example.hq.spike.ui.theme.sideSafe
import example.hq.spike.ui.webhost.WebHostScreen
import example.hq.spike.ui.webhost.WebPage

/**
 * The app's front door on a phone that shows another phone's HQ: the other HQ once it answers, and until then the reason
 * and a way out. It covers the shell, as the first-run flow does, so a phone with no HQ of its own never opens to an empty one.
 * [onClose] goes on to this phone's own HQ; the follow target is kept, so Pair a device still opens the other one again.
 */
@Composable
fun FollowFront(onClose: () -> Unit) {
    val context = LocalContext.current
    val activity = generateSequence(context) { (it as? ContextWrapper)?.baseContext }.filterIsInstance<Activity>().firstOrNull()
    val bridge by BridgeSupervisor.state.collectAsStateWithLifecycle()
    when (val f = bridge.follow) {
        // Back on the first page leaves the app as it would on the other phone; Settings in the page is the way to this device's own HQ.
        is FollowState.Showing -> {
            val asked = MirrorAsk.ask
            WebHostScreen(
                page = WebPage.Hub, onClose = { MirrorAsk.clear(); onClose() }, onBackAtRoot = { activity?.moveTaskToBack(true) },
                entry = asked?.path, turn = asked?.turn ?: 0, words = asked?.words, onWordsHanded = { asked?.let { MirrorAsk.handed(it.turn) } },
            )
        }
        else -> {
            BackHandler(onBack = onClose)
            Column(
                Modifier.fillMaxSize().background(Mts.Surface000).statusBarsPadding().navigationBarsPadding().sideSafe().imePadding()
                    .verticalScroll(rememberScrollState()).padding(horizontal = 24.dp, vertical = 24.dp),
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                Text(PairingWords.FOLLOW_FRONT_TITLE, style = HqType.H2, color = Mts.Ink)
                val target = BridgeSupervisor.followTarget(context)
                // Idle with a target: the bridge is still starting and has not asked yet. Idle with none: the target was cleared while this was open.
                Text(if (f == FollowState.Idle && target != null) PairingWords.FOLLOW_ASKING else PairingWords.followLine(f), style = HqType.Body, color = Mts.InkMuted)
                if (target != null) PillButton(PairingWords.TRY_AGAIN, tag = "follow-front-again") { BridgeSupervisor.startFollowing(context, target) }
                PillButton(PairingWords.FOLLOW_FRONT_OWN, primary = false, tag = "follow-front-own") { onClose() }
            }
        }
    }
}
