package example.hq.spike.ui.shell

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import example.hq.spike.R
import example.hq.spike.data.HqServices
import example.hq.spike.data.WhatsNewDoc
import example.hq.spike.data.WhatsNewRelease
import example.hq.spike.data.WhatsNewSeen
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import example.hq.spike.ui.theme.asHeading

/** This build's list of changes, for the Update page in Settings; null until HQ has answered, or when it has no list. */
val LocalWhatsNew = staticCompositionLocalOf<WhatsNewDoc?> { null }

/** What the shell knows about the list: the file, and the releases to show now (empty until an update installs). */
@Stable
class WhatsNewState {
    var doc by mutableStateOf<WhatsNewDoc?>(null)
    var pending by mutableStateOf<List<WhatsNewRelease>>(emptyList())
}

/**
 * Reads the list once HQ answers and the app is not locked. After an update it fills [WhatsNewState.pending] with what is
 * newer than the last build the owner closed the list for; the dialog records the build when it closes.
 */
@Composable
fun rememberWhatsNew(ready: Boolean): WhatsNewState {
    val state = remember { WhatsNewState() }
    val context = LocalContext.current.applicationContext
    LaunchedEffect(ready) {
        if (!ready || state.doc != null) return@LaunchedEffect
        val doc = HqServices.get(context).client.whatsNew() ?: return@LaunchedEffect
        state.doc = doc
        val open = doc.onOpen(WhatsNewSeen.read(context))
        open.record?.let { WhatsNewSeen.write(context, it) }
        state.pending = open.show
    }
    return state
}

/** Shown once after an update. Closing it records the build, so the next one shows only what is newer. */
@Composable
fun WhatsNewPopupHost(state: WhatsNewState) {
    val doc = state.doc ?: return
    if (state.pending.isEmpty()) return
    val context = LocalContext.current.applicationContext
    WhatsNewDialog(state.pending, doc.build, byRelease = false) {
        WhatsNewSeen.write(context, doc.build)
        state.pending = emptyList()
    }
}

/** The list as a dialog: one heading per area, or one per release when [byRelease]. The one button is the only way out besides Back. */
@Composable
fun WhatsNewDialog(releases: List<WhatsNewRelease>, build: Int, byRelease: Boolean, onClose: () -> Unit) {
    // After an update a tap beside the list does not close it: the one button and Back are the ways out, as said above, so a stray
    // touch cannot record the build as read before the owner has seen the lines. The list opened from Settings closes on that tap.
    Dialog(onDismissRequest = onClose, properties = DialogProperties(dismissOnClickOutside = byRelease)) {
        Column(Modifier.fillMaxWidth().heightIn(max = 560.dp).clip(RoundedCornerShape(12.dp)).background(Mts.Surface200).padding(20.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(stringResource(R.string.wn_title), style = HqType.ScreenTitle, color = Mts.Ink, modifier = Modifier.asHeading())
            Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                if (!byRelease) Text(stringResource(R.string.wn_updated, build.toString()), style = HqType.BodySm, color = Mts.InkMuted)
                if (byRelease) {
                    releases.filter { it.lines.isNotEmpty() }.forEach { r ->
                        Text(stringResource(R.string.wn_release_line, r.build.toString(), r.date), style = HqType.BodyBold, color = Mts.Ink, modifier = Modifier.asHeading())
                        Areas(WhatsNewDoc.byArea(listOf(r)), 0)
                    }
                } else {
                    Areas(WhatsNewDoc.byArea(releases), WhatsNewDoc.POPUP_LINES)
                }
            }
            TextButton(onClose, Modifier.fillMaxWidth().heightIn(min = 48.dp)) { Text(stringResource(R.string.wn_got_it), style = HqType.BodyBold, color = Mts.BrandBlue) }
        }
    }
}

private fun areaWords(area: String): Int = when (area) {
    "phone" -> R.string.wn_group_phone
    "desktop" -> R.string.wn_group_desktop
    "engine" -> R.string.wn_group_engine
    else -> R.string.wn_group_hq
}

/** The grouped lines; a [max] over zero keeps that many and says how many more there are. */
@Composable
private fun Areas(groups: List<Pair<String, List<String>>>, max: Int) {
    val (shown, left) = if (max > 0) WhatsNewDoc.limit(groups, max) else groups to 0
    shown.forEach { (area, lines) ->
        Text(stringResource(areaWords(area)), style = HqType.BodyBold, color = Mts.Ink, modifier = Modifier.asHeading())
        lines.forEach { Text("• $it", style = HqType.BodySm, color = Mts.Ink, modifier = Modifier.padding(start = 4.dp)) }
    }
    if (left > 0) Text(stringResource(R.string.wn_more, left.toString()), style = HqType.BodySm, color = Mts.InkMuted)
}
