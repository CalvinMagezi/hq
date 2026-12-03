package example.hq.spike.ui.settings

import android.content.Context
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.safe.BackupSetup
import example.hq.spike.ui.pairing.ProtectScreen
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import java.util.Random
import kotlinx.coroutines.launch

private sealed interface SetupPhase {
    data object Making : SetupPhase
    class Words(val list: List<String>) : SetupPhase
    class Check(val list: List<String>, val first: Int, val second: Int, val wrong: Boolean) : SetupPhase
    data object Saving : SetupPhase
    class Failed(@androidx.annotation.StringRes val sentence: Int) : SetupPhase
}

/**
 * Turn on backups: HQ makes seven words, the owner writes them down and types two of them back, and only then are backups switched on.
 * Leaving at any point before that throws the key away, so no backup is ever sealed with words nobody kept. The words stay in memory
 * while this sheet is open and nowhere else, and the screen is kept out of screenshots.
 */
@Composable
internal fun TurnOnBackupSheet(onClose: () -> Unit, onTurnedOn: () -> Unit) {
    val context: Context = LocalContext.current
    val scope = rememberCoroutineScope()
    var phase by remember { mutableStateOf<SetupPhase>(SetupPhase.Making) }
    var done by remember { mutableStateOf(false) }
    ProtectScreen(secret = true)
    LaunchedEffect(Unit) {
        val made = BackupSetupRunner.makeWords(context)
        phase = if (made == null) SetupPhase.Failed(R.string.bk_words_failed) else SetupPhase.Words(made)
    }
    DisposableEffect(Unit) { onDispose { if (!done) BackupSetupRunner.discard(context) } }
    BackHandler(onBack = onClose)
    Sheet(onClose) {
        Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            when (val p = phase) {
                SetupPhase.Making -> {
                    Text(stringResource(R.string.bk_words_title), style = HqType.H2, color = Mts.Ink)
                    Text(stringResource(R.string.bk_words_making), style = HqType.BodySm, color = Mts.InkMuted)
                }
                is SetupPhase.Words -> {
                    Text(stringResource(R.string.bk_words_title), style = HqType.H2, color = Mts.Ink)
                    Text(stringResource(R.string.bk_words_intro), style = HqType.BodySm, color = Mts.Ink)
                    WordList(p.list)
                    Text(stringResource(R.string.bk_words_no_recovery), style = HqType.BodySm, color = Mts.Ink)
                    Text(stringResource(R.string.bk_words_once), style = HqType.BodySm, color = Mts.InkMuted)
                    CardButton(stringResource(R.string.bk_words_wrote), true) {
                        val (a, b) = BackupSetup.positions(Random())
                        phase = SetupPhase.Check(p.list, a, b, false)
                    }
                    CardButton(stringResource(R.string.bk_cancel), false, onClose)
                }
                is SetupPhase.Check -> CheckWords(
                    p, onBack = { phase = SetupPhase.Words(p.list) }, onWrong = { phase = SetupPhase.Check(p.list, p.first, p.second, true) },
                    onRight = {
                        phase = SetupPhase.Saving
                        scope.launch {
                            when (val r = BackupSetupRunner.turnOn(context)) {
                                BackupSetupRunner.Outcome.Done -> { done = true; onTurnedOn() }
                                is BackupSetupRunner.Outcome.Failed -> phase = SetupPhase.Failed(r.sentence)
                            }
                        }
                    },
                )
                SetupPhase.Saving -> Text(stringResource(R.string.bk_words_making), style = HqType.BodySm, color = Mts.InkMuted)
                is SetupPhase.Failed -> {
                    Text(stringResource(p.sentence), style = HqType.BodySm, color = Mts.DangerText)
                    CardButton(stringResource(R.string.bk_got_it), false, onClose)
                }
            }
        }
    }
}

@Composable
private fun WordList(words: List<String>) {
    val shape = RoundedCornerShape(12.dp)
    Column(
        Modifier.fillMaxWidth().clip(shape).background(Mts.Surface000).border(1.dp, Mts.Line, shape).padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        words.forEachIndexed { i, word ->
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                Text("${i + 1}", style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(end = 4.dp))
                Text(word, style = HqType.Body.copy(fontFamily = FontFamily.Monospace), color = Mts.Ink)
            }
        }
    }
}

@Composable
private fun CheckWords(p: SetupPhase.Check, onBack: () -> Unit, onWrong: () -> Unit, onRight: () -> Unit) {
    var one by remember { mutableStateOf("") }
    var two by remember { mutableStateOf("") }
    Text(stringResource(R.string.bk_words_check_title), style = HqType.H2, color = Mts.Ink)
    Text(stringResource(R.string.bk_words_check_body, p.first + 1, p.second + 1), style = HqType.BodySm, color = Mts.Ink)
    WordField(stringResource(R.string.bk_words_check_label, p.first + 1), one, p.wrong) { one = it }
    WordField(stringResource(R.string.bk_words_check_label, p.second + 1), two, p.wrong) { two = it }
    if (p.wrong) Text(stringResource(R.string.bk_words_check_wrong), style = HqType.BodySm, color = Mts.DangerText)
    CardButton(stringResource(R.string.bk_words_check_go), one.isNotBlank() && two.isNotBlank()) {
        if (BackupSetup.matches(p.list, p.first, one) && BackupSetup.matches(p.list, p.second, two)) onRight() else onWrong()
    }
    CardButton(stringResource(R.string.bk_words_back), false, onBack)
}

@Composable
private fun WordField(label: String, value: String, bad: Boolean, onChange: (String) -> Unit) {
    val field = RoundedCornerShape(12.dp)
    Column(
        Modifier.fillMaxWidth().heightIn(min = 64.dp).clip(field).background(Mts.Surface000).border(2.dp, if (bad) Mts.DangerText else Mts.Line, field)
            .padding(start = 16.dp, top = 8.dp, end = 16.dp, bottom = 8.dp),
    ) {
        Text(label, style = HqType.Caption.copy(fontWeight = androidx.compose.ui.text.font.FontWeight.Bold), color = if (bad) Mts.DangerText else Mts.InkMuted)
        BasicTextField(
            value, onChange, Modifier.fillMaxWidth(), singleLine = true,
            textStyle = HqType.Body.copy(color = Mts.Ink, fontFamily = FontFamily.Monospace), cursorBrush = SolidColor(Mts.Ink),
            keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Next),
        )
    }
}
