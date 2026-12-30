package example.hq.spike.ui.kibiina

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.KibiinaWaiting
import example.hq.spike.ui.helpers.OutlineButton
import example.hq.spike.ui.inbox.PrimaryButton
import example.hq.spike.ui.secrets.SecretEntryGuard
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import kotlinx.coroutines.launch

/**
 * The words of a circle HQ just started. They are asked for only when the owner taps, held in this card's memory and dropped on
 * Hide, on "I wrote them down" or when the card leaves. While they are on screen the window is kept out of screenshots.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun KibiinaWordsCard(
    waiting: KibiinaWaiting,
    onShow: suspend () -> List<String>,
    onDone: suspend () -> Unit,
    modifier: Modifier = Modifier,
) {
    // Plain remember, never rememberSaveable: a saved value would sit in the instance-state bundle.
    var words by remember(waiting) { mutableStateOf<List<String>>(emptyList()) }
    var busy by remember(waiting) { mutableStateOf(false) }
    var failed by remember(waiting) { mutableStateOf<Int?>(null) }
    val scope = rememberCoroutineScope()
    SecretEntryGuard(words.isNotEmpty())
    KeepScreenOn(words.isNotEmpty())

    fun attempt(failure: Int, step: suspend () -> Unit) {
        busy = true
        failed = null
        scope.launch {
            try {
                step()
            } catch (e: HqUnavailable) {
                failed = failure
            } finally {
                busy = false
            }
        }
    }

    val shape = RoundedCornerShape(16.dp)
    Column(
        modifier.fillMaxWidth().testTag("kibiina-words").background(Mts.Surface100, shape).border(1.dp, Mts.Hairline, shape).padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Text(stringResource(R.string.kibiina_words_title, waiting.circle), style = HqType.BodyBold, color = Mts.Ink)
        Text(stringResource(R.string.kibiina_words_body, waiting.computer), style = HqType.BodySm, color = Mts.Ink)
        Text(stringResource(R.string.kibiina_words_kept), style = HqType.BodySm, color = Mts.InkMuted)
        if (words.isNotEmpty()) Words(words)
        failed?.let { Text(stringResource(it), style = HqType.BodySm, color = Mts.DangerText) }
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            if (words.isEmpty()) {
                PrimaryButton(stringResource(R.string.kibiina_words_show), Modifier.testTag("kibiina-show"), enabled = !busy, busy = busy) {
                    attempt(R.string.kibiina_words_failed) { words = onShow() }
                }
            } else {
                OutlineButton(stringResource(R.string.kibiina_words_hide), Modifier.testTag("kibiina-hide")) { words = emptyList() }
                PrimaryButton(stringResource(R.string.kibiina_words_done), Modifier.testTag("kibiina-done"), enabled = !busy, busy = busy) {
                    attempt(R.string.kibiina_words_done_failed) {
                        onDone()
                        words = emptyList()
                    }
                }
            }
        }
    }
}

/** The words numbered down two columns, as they are copied onto paper; one column when the text is large. */
@Composable
private fun Words(words: List<String>) {
    val columns = if (LocalDensity.current.fontScale > TWO_COLUMNS_UP_TO) 1 else 2
    val rows = (words.size + columns - 1) / columns
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        words.withIndex().chunked(rows).forEach { column ->
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                column.forEach { (i, word) ->
                    Text("${(i + 1).toString().padStart(2)}. $word", style = HqType.BodyBold.copy(fontFamily = FontFamily.Monospace), color = Mts.Ink, modifier = Modifier.testTag("kibiina-word"))
                }
            }
        }
    }
}

/** Writing the words down takes longer than the screen's timeout. */
@Composable
private fun KeepScreenOn(on: Boolean) {
    val view = LocalView.current
    DisposableEffect(view, on) {
        val before = view.keepScreenOn
        if (on) view.keepScreenOn = true
        onDispose { view.keepScreenOn = before }
    }
}

private const val TWO_COLUMNS_UP_TO = 1.15f
