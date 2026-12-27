package example.hq.spike.ui.firstrun

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.ChatgptSignIn
import example.hq.spike.data.ChatgptState
import example.hq.spike.ui.chat.Spinner
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import org.json.JSONObject

/** The whole ChatGPT connection on one panel: the first-run step and the Settings dialog both show this. */
@Composable
fun ChatgptPanel(onDone: () -> Unit, onBack: () -> Unit) {
    val context = LocalContext.current
    val state by ChatgptSignIn.state.collectAsState()
    var answer by rememberSaveable { mutableStateOf(true) }
    var background by rememberSaveable { mutableStateOf(true) }
    var pasted by rememberSaveable { mutableStateOf("") }

    LaunchedEffect(Unit) { ChatgptSignIn.refresh(context) }

    val start = {
        pasted = ""
        ChatgptSignIn.start(context, answer, background)
    }
    when (val s = state) {
        is ChatgptState.Connected -> Connected(s, onDone, onAgain = start)
        is ChatgptState.Failed -> {
            Message("${s.message} ${s.next}".trim())
            GreenPill(stringResource(R.string.chatgpt_try_again), onClick = start)
            TextAction(FirstRunWords.BACK, onClick = onBack)
        }
        is ChatgptState.Waiting -> {
            GreenPill(stringResource(R.string.chatgpt_open)) { ChatgptSignIn.open(context, s.url) }
            Busy(stringResource(R.string.chatgpt_waiting))
            Text(stringResource(R.string.chatgpt_come_back), style = HqType.BodySm, color = Mts.InkMuted)
            Text(stringResource(R.string.chatgpt_paste_line), style = HqType.BodySm, color = Mts.InkMuted)
            PlainField(stringResource(R.string.chatgpt_paste_label), pasted, "http://127.0.0.1", keyboard = KeyboardType.Uri) { pasted = it }
            s.rejected?.let { Message(it) }
            OutlinePill(stringResource(R.string.chatgpt_paste_button), enabled = pasted.isNotBlank()) { ChatgptSignIn.paste(context, pasted) }
            TextAction(stringResource(R.string.chatgpt_cancel)) { ChatgptSignIn.cancel(context) }
        }
        ChatgptState.Starting -> Busy(stringResource(R.string.chatgpt_starting))
        ChatgptState.Checking -> Busy(stringResource(R.string.chatgpt_checking))
        ChatgptState.Unknown, ChatgptState.Idle -> {
            Choice(stringResource(R.string.chatgpt_answer), stringResource(R.string.chatgpt_answer_line), answer) { answer = it }
            Choice(stringResource(R.string.chatgpt_background), stringResource(R.string.chatgpt_background_line), background) { background = it }
            GreenPill(stringResource(R.string.chatgpt_connect), onClick = start)
            TextAction(FirstRunWords.BACK, onClick = onBack)
        }
    }
}

@Composable
private fun Connected(s: ChatgptState.Connected, onDone: () -> Unit, onAgain: () -> Unit) {
    val context = LocalContext.current
    Message(stringResource(R.string.chatgpt_connected), good = true)
    if (s.email.isNotBlank()) Text(stringResource(R.string.chatgpt_connected_as, s.email), style = HqType.BodySm, color = Mts.InkMuted)
    Text(
        if (s.answering) stringResource(R.string.chatgpt_answers_with, s.model) else stringResource(R.string.chatgpt_not_answering),
        style = HqType.Body, color = Mts.Ink,
    )
    Text(stringResource(R.string.chatgpt_usage_line), style = HqType.BodySm, color = Mts.InkMuted)
    if (s.models.size > 1) {
        Text(stringResource(R.string.chatgpt_model_label), style = HqType.BodySmBold, color = Mts.InkMuted)
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            s.models.forEach { (id, name) ->
                ChoiceRow(name, id == s.model, true) { ChatgptSignIn.change(context, JSONObject().put("model", id)) }
            }
        }
    }
    Choice(stringResource(R.string.chatgpt_answer), stringResource(R.string.chatgpt_answer_line), s.answering) {
        ChatgptSignIn.change(context, JSONObject().put("answer", it))
    }
    Choice(stringResource(R.string.chatgpt_background), stringResource(R.string.chatgpt_background_line), s.background) {
        ChatgptSignIn.change(context, JSONObject().put("background", it))
    }
    GreenPill(stringResource(R.string.chatgpt_done), onClick = onDone)
    TextAction(stringResource(R.string.chatgpt_sign_in_again), onClick = onAgain)
    TextAction(stringResource(R.string.chatgpt_sign_out)) { ChatgptSignIn.signOut(context) }
}

@Composable
private fun Busy(line: String) {
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
        Spinner(20)
        Text(line, style = HqType.Body, color = Mts.Ink)
    }
}

@Composable
private fun Choice(title: String, line: String, on: Boolean, onChange: (Boolean) -> Unit) {
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text(title, style = HqType.BodyBold, color = Mts.Ink)
            Text(line, style = HqType.BodySm, color = Mts.InkMuted)
        }
        Switch(checked = on, onCheckedChange = onChange, colors = SwitchDefaults.colors(checkedTrackColor = Mts.BrandGreen, checkedThumbColor = Mts.OnGreen, checkedBorderColor = Mts.BrandGreen))
    }
}

/** The first-run screen: a title, then the panel. */
@Composable
fun ChatgptStep(onNext: () -> Unit, onBack: () -> Unit) {
    Heading(stringResource(R.string.chatgpt_title), stringResource(R.string.chatgpt_line))
    ChatgptPanel(onDone = onNext, onBack = onBack)
}
