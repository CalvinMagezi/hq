package example.hq.spike.ui.inbox

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import example.hq.spike.R
import example.hq.spike.data.RequestMail
import example.hq.spike.data.RequestView
import example.hq.spike.ui.theme.HqKeyboard
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/** A message or a value longer than this is cut on a closed card. */
private const val CLIP_CHARS = 700
private const val CLIP_LINES = 12
private const val NOTE_CHARS = 500

internal object RequestText {
    private fun isLong(text: String): Boolean = text.length > CLIP_CHARS || text.count { it == '\n' } >= CLIP_LINES

    fun clip(text: String): String = if (!isLong(text)) text else text.split('\n').take(CLIP_LINES).joinToString("\n").take(CLIP_CHARS).trimEnd() + "…"

    /** Whether a closed card leaves out part of the request. Recipients are never left out. */
    fun isCut(view: RequestView): Boolean {
        val mail = view.mail
        return if (mail != null) isLong(mail.body) || mail.also.any { isLong(it.value) }
        else view.rows.any { isLong(it.value) } || view.notes.any(::isLong)
    }
}

/** The request as it will go: who gets it, what it says, what is attached. [full] shows every word. */
@Composable
internal fun RequestBox(view: RequestView, full: Boolean, onOpen: (path: String, name: String) -> Unit) {
    val show: (String) -> String = { if (full) it else RequestText.clip(it) }
    val mail = view.mail
    Column(Modifier.fillMaxWidth().testTag("request"), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        if (mail != null) MailHead(mail, show)
        for (row in view.rows) Line(row.label, show(row.value))
        Attached(view, onOpen)
        if (mail != null) MailMessage(mail, show)
        for (note in view.notes) Text(show(note), style = HqType.BodySm, color = Mts.Ink)
        view.why?.let { why ->
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(stringResource(R.string.request_why, view.who.orEmpty()), style = HqType.Caption, color = Mts.InkMuted)
                Text(why, style = HqType.BodySm, color = Mts.Ink)
            }
        }
    }
}

@Composable
private fun Line(label: String, value: String) {
    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
        Text(label, style = HqType.Caption, color = Mts.InkMuted)
        Text(value, style = HqType.BodySm.copy(fontSize = 15.sp, lineHeight = 22.sp), color = Mts.Ink)
    }
}

@Composable
private fun MailHead(mail: RequestMail, show: (String) -> String) {
    mail.original?.let { o ->
        val about = if (o.subject == null && o.from == null) {
            stringResource(R.string.request_original_unseen)
        } else {
            stringResource(R.string.request_original, o.subject ?: stringResource(R.string.request_no_subject), o.from ?: "?")
        }
        Line(stringResource(if (mail.kind == "forward") R.string.request_forwarding else R.string.request_reply_to), about)
    }
    mail.from?.let { Line(stringResource(R.string.request_from), it) }
    val to = when {
        mail.to.isNotEmpty() -> mail.to.joinToString("\n")
        mail.kind == "reply" -> stringResource(R.string.request_to_sender)
        else -> stringResource(R.string.request_no_recipient)
    }
    Line(stringResource(R.string.request_to), to)
    if (mail.cc.isNotEmpty()) Line(stringResource(R.string.request_cc), mail.cc.joinToString("\n"))
    if (mail.bcc.isNotEmpty()) Line(stringResource(R.string.request_bcc), mail.bcc.joinToString("\n"))
    // A reply or a forward keeps the earlier subject when it names none.
    if (mail.subject != null || mail.original == null) Line(stringResource(R.string.request_subject), mail.subject ?: stringResource(R.string.request_no_subject))
    mail.sendAt?.let { Line(stringResource(R.string.request_send_at), it) }
    for (row in mail.also) Line(row.label, show(row.value))
}

@Composable
private fun Attached(view: RequestView, onOpen: (String, String) -> Unit) {
    // A file HQ lists itself is not listed twice.
    val held = view.mail?.attachments.orEmpty().filter { name -> view.files.none { it.name == name || it.path == name } }
    if (held.isEmpty() && view.files.isEmpty()) return
    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
        Text(stringResource(R.string.request_attached), style = HqType.Caption, color = Mts.InkMuted)
        for (file in view.files) {
            val path = file.path
            if (path == null) {
                Text(file.name, style = HqType.BodySm, color = Mts.Ink)
            } else {
                Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button) { onOpen(path, file.name) }, contentAlignment = Alignment.CenterStart) {
                    Text(stringResource(R.string.request_open_file, file.name), style = HqType.BodySmBold, color = Mts.BrandBlue)
                }
            }
        }
        for (name in held) Text(name, style = HqType.BodySm, color = Mts.Ink)
        if (held.isNotEmpty()) Text(stringResource(R.string.request_attached_unseen), style = HqType.Caption, color = Mts.InkMuted)
    }
}

@Composable
private fun MailMessage(mail: RequestMail, show: (String) -> String) {
    val shape = RoundedCornerShape(12.dp)
    Box(Modifier.fillMaxWidth().clip(shape).background(Mts.Surface000).border(1.dp, Mts.Hairline, shape).padding(12.dp).testTag("request-message")) {
        if (mail.body.isEmpty()) {
            Text(stringResource(R.string.request_empty), style = HqType.BodySm, color = Mts.InkMuted)
        } else {
            Text(show(mail.body), style = HqType.BodySm.copy(fontSize = 15.sp, lineHeight = 22.sp), color = Mts.Ink)
        }
    }
    if (mail.quotesOriginal) Text(stringResource(R.string.request_quotes_original), style = HqType.Caption, color = Mts.InkMuted)
    if (mail.addsSignature) Text(stringResource(R.string.request_signature), style = HqType.Caption, color = Mts.InkMuted)
    if (mail.formatted) Text(stringResource(R.string.request_formatted), style = HqType.Caption, color = Mts.InkMuted)
}

/** A no that says why, for the connection that asked to read. */
@Composable
internal fun DeclineWithReason(id: String, who: String, enabled: Boolean, onSend: (String) -> Unit) {
    var open by rememberSaveable(id) { mutableStateOf(false) }
    var note by rememberSaveable(id) { mutableStateOf("") }
    if (!open) {
        TextButton(stringResource(R.string.request_decline_why), enabled = enabled) { open = true }
        return
    }
    val shape = RoundedCornerShape(12.dp)
    BasicTextField(
        value = note,
        onValueChange = { note = it.take(NOTE_CHARS) },
        enabled = enabled,
        textStyle = HqType.Body.copy(color = Mts.Ink),
        cursorBrush = SolidColor(Mts.Ink),
        keyboardOptions = HqKeyboard.Sentences,
        modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(shape).background(Mts.Surface000).border(1.dp, Mts.Line, shape).padding(horizontal = 14.dp, vertical = 12.dp).testTag("decline-note"),
        decorationBox = { inner -> Box { if (note.isEmpty()) Text(stringResource(R.string.request_decline_note, who), style = HqType.Body, color = Mts.InkMuted); inner() } },
    )
    TextButton(stringResource(R.string.request_decline_send), enabled = enabled && note.isNotBlank()) { onSend(note.trim()) }
}
