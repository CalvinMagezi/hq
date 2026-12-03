package example.hq.spike.ui.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import example.hq.spike.R
import example.hq.spike.ui.chat.blocks.IconAction
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.shell.Words
import example.hq.spike.ui.shell.rememberWords
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

private val Small = HqType.Caption.copy(fontSize = 13.sp, lineHeight = 18.sp)

/** The words of the "This reply" block of What HQ used. */
object UsedWords {
    /** "6 steps · 14 s": how many steps the reply took and how long they ran; the seconds are left out when HQ did not time them. */
    fun thisReply(w: Words, usage: ReplyUsage): String {
        val steps = w.n(R.plurals.chat_ctx_steps, usage.steps, usage.steps)
        val seconds = usage.seconds?.let { w.s(R.string.chat_live_seconds, it) }
        return listOfNotNull(steps, seconds).joinToString(" · ")
    }
}

/**
 * What HQ used for one reply, over a dimmed screen: the notes it read ("Already used"), the web pages it opened ("Sources"),
 * and how many steps and seconds the reply took. It replaces the Context tab. The cost is not shown: HQ does not keep one per reply yet.
 */
@Composable
fun UsedSheet(usage: ReplyUsage, onOpenNote: (String) -> Unit, onOpenPage: (String) -> Unit, onClose: () -> Unit) {
    val w = rememberWords()
    SheetFrame(onClose, top = 90.dp) {
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(start = 16.dp, end = 16.dp, bottom = 24.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(stringResource(R.string.chat_what_used), style = HqType.H2, color = Mts.Ink, modifier = Modifier.weight(1f))
                IconAction(HqIcons.Close, stringResource(R.string.close), iconSize = 24.dp, onClick = onClose)
            }
            Heading(stringResource(R.string.chat_ctx_used))
            if (usage.notes.isEmpty()) Text(stringResource(R.string.chat_used_none_notes), style = HqType.BodySm, color = Mts.InkMuted)
            usage.notes.forEach { n -> UsedRow(HqIcons.Notes, n.title, stringResource(R.string.chat_used_note), stringResource(R.string.chat_pane_open_vault)) { onOpenNote(n.path) } }
            Heading(stringResource(R.string.chat_ctx_sources))
            if (usage.pages.isEmpty()) Text(stringResource(R.string.chat_used_none_pages), style = HqType.BodySm, color = Mts.InkMuted)
            usage.pages.forEach { p -> UsedRow(HqIcons.Link, p.label, stringResource(R.string.chat_used_page), stringResource(R.string.chat_saved_open)) { onOpenPage(p.url) } }
            Heading(stringResource(R.string.chat_ctx_this_reply))
            Text(UsedWords.thisReply(w, usage), style = HqType.Body, color = Mts.Ink, modifier = Modifier.padding(top = 2.dp))
        }
    }
}

@Composable
private fun Heading(text: String) {
    Text(text.uppercase(), style = HqType.Group.copy(letterSpacing = 0.06.em), color = Mts.InkMuted, modifier = Modifier.padding(top = 12.dp))
}

/** One note or page: its name, what kind it is, and the word that opens it. */
@Composable
private fun UsedRow(icon: androidx.compose.ui.graphics.vector.ImageVector, title: String, kind: String, open: String, onOpen: () -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    Row(
        Modifier.fillMaxWidth().heightIn(min = 64.dp).clip(shape).background(Mts.Surface000).clickable(role = Role.Button, onClick = onOpen).padding(horizontal = 12.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(40.dp).background(Mts.Surface200, RoundedCornerShape(10.dp)), contentAlignment = Alignment.Center) { Icon(icon, null, Modifier.size(22.dp), tint = Mts.Ink) }
        Column(Modifier.weight(1f)) {
            Text(title, style = HqType.BodyBold, color = Mts.Ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
            Text(kind, style = Small, color = Mts.InkMuted)
        }
        Text(open, style = HqType.BodySmBold, color = Mts.BrandBlue)
    }
}
