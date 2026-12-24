package example.hq.spike.ui.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.TeamInfo
import example.hq.spike.data.TeamMember
import example.hq.spike.ui.shell.ConfirmDialog
import example.hq.spike.ui.shell.ConfirmKind
import example.hq.spike.ui.shell.ConfirmWords
import example.hq.spike.ui.shell.DangerButton
import example.hq.spike.ui.shell.SheetBackHandler
import example.hq.spike.ui.shell.SheetScrim
import example.hq.spike.ui.shell.Words
import example.hq.spike.ui.shell.rememberSheetDrag
import example.hq.spike.ui.shell.rememberWords
import example.hq.spike.ui.shell.sheetDrag
import example.hq.spike.ui.shell.sheetTop
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

private val SheetShape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp)
private val SheetTop = 152.dp
private val CircleSize = 56.dp
private val ItemWidth = 72.dp
private val MemberCircle = 32.dp

/** The words about a team, built from the server's facts and the one catalogue. Pure, so tests read them without a screen. */
object TeamWords {
    /** The team's name: the first line of its goal, else a plain name. */
    fun title(w: Words, t: TeamInfo): String = t.goal.ifBlank { w.s(R.string.teams_no_goal) }

    /** What the team is doing now: how many work and how many wait on the owner. */
    fun line(w: Words, t: TeamInfo): String = when {
        t.state == "settled" -> w.s(R.string.teams_settled)
        t.live == 0 -> w.s(R.string.teams_quiet)
        t.waiting > 0 -> w.n(R.plurals.teams_working, t.live, t.live) + " · " + w.n(R.plurals.teams_waiting, t.waiting, t.waiting)
        else -> w.n(R.plurals.teams_working, t.live, t.live)
    }

    /** What a screen reader says for a team's circle. */
    fun describe(w: Words, t: TeamInfo): String = "${title(w, t)}, ${line(w, t)}"

    /** One member's state in a word. */
    fun state(w: Words, m: TeamMember): String = when {
        m.waiting -> w.s(R.string.teams_member_waiting)
        m.working -> w.s(R.string.teams_member_working)
        m.status == "running" || m.status == "done" || m.status == "completed" -> w.s(R.string.teams_member_done)
        else -> w.s(R.string.teams_member_ended)
    }

    /** Two letters for a member: its agent's, or HQ's own mark for an in-process look-up. */
    fun initials(m: TeamMember): String = if (m.harness == "in-process") "HQ" else HelperStories.initials(m.harness)
}

/** One circle over the chat for a team that works: how many helpers work inside it, its goal under it, a blue dot while any waits on the owner. */
@Composable
internal fun TeamCircle(t: TeamInfo, description: String, onOpen: (String) -> Unit) {
    Column(
        Modifier.width(ItemWidth).heightIn(min = 48.dp).clip(RoundedCornerShape(12.dp)).clickable(role = Role.Button) { onOpen(t.id) }
            .semantics { contentDescription = description }.testTag("team-${t.id}"),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box(Modifier.size(CircleSize), contentAlignment = Alignment.Center) {
            Box(Modifier.size(CircleSize - 8.dp).clip(CircleShape).border(2.dp, Mts.BrandGreen, CircleShape).background(Mts.Surface200), contentAlignment = Alignment.Center) {
                Text(t.live.toString(), style = HqType.BodyBold, color = Mts.Ink, modifier = Modifier.clearAndSetSemantics {})
            }
            if (t.waiting > 0) Box(Modifier.align(Alignment.TopEnd).size(14.dp).clip(CircleShape).background(Mts.BrandBlue).clearAndSetSemantics {})
        }
        Text(t.goal.ifBlank { stringResource(R.string.teams_no_goal) }, style = HqType.Caption, color = if (t.waiting > 0) Mts.BrandBlue else Mts.InkMuted, maxLines = 1, overflow = TextOverflow.Ellipsis, textAlign = TextAlign.Center, modifier = Modifier.padding(top = 2.dp).clearAndSetSemantics {})
    }
}

/** A team's sheet: its goal, how it stands, each member with what it last said, and one Stop for the whole team. Back or the dim closes it. */
@Composable
fun TeamSheet(sessions: SessionsUi, actions: ChatActions) {
    val team = sessions.openedTeam ?: return
    val w = rememberWords()
    val drag = rememberSheetDrag(actions.onCloseTeam)
    SheetBackHandler(drag)
    var confirming by remember(team.id) { mutableStateOf(false) }
    val stopping = team.id in sessions.stoppingTeams
    Box(Modifier.fillMaxSize().testTag("team-sheet")) {
        SheetScrim(drag)
        Column(Modifier.align(Alignment.BottomCenter).fillMaxWidth().padding(top = sheetTop(SheetTop)).sheetDrag(drag).clip(SheetShape).background(Mts.Surface100).navigationBarsPadding()) {
            Box(Modifier.padding(top = 12.dp, bottom = 12.dp).size(width = 32.dp, height = 4.dp).align(Alignment.CenterHorizontally).background(Mts.Line, RoundedCornerShape(2.dp)))
            Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(TeamWords.title(w, team), style = HqType.H2, color = Mts.Ink, maxLines = 3, overflow = TextOverflow.Ellipsis)
                    Text(TeamWords.line(w, team), style = HqType.BodySm, color = if (team.waiting > 0) Mts.BrandBlue else Mts.InkMuted)
                    if (team.rollupReady) Text(stringResource(R.string.teams_rollup_ready), style = HqType.Caption, color = Mts.InkMuted)
                }
                Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClick = { drag.dismiss() }).padding(horizontal = 12.dp), contentAlignment = Alignment.Center) {
                    Text(stringResource(R.string.close), style = HqType.BodyBold, color = Mts.Ink)
                }
            }
            Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()).padding(horizontal = 16.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                for (m in team.members) MemberRow(w, m)
                val hidden = team.memberCount - team.members.size
                if (hidden > 0) Text(w.n(R.plurals.teams_more, hidden, hidden), style = HqType.Caption, color = Mts.InkMuted)
            }
            if (team.live > 0) Box(Modifier.padding(16.dp)) {
                val label = stringResource(R.string.teams_stop_named, TeamWords.title(w, team))
                DangerButton(stringResource(R.string.teams_stop), Modifier.fillMaxWidth().semantics { contentDescription = label }.testTag("team-stop"), enabled = !stopping, busy = stopping) { confirming = true }
            }
        }
        if (confirming && !stopping) {
            val words = ConfirmWords(
                title = stringResource(R.string.teams_stop_title),
                body = w.n(R.plurals.teams_stop_body, team.live, team.live),
                keep = stringResource(R.string.teams_stop_keep),
                act = stringResource(R.string.teams_stop),
                busy = stringResource(R.string.confirm_busy_stopping),
                kind = ConfirmKind.Red,
            )
            ConfirmDialog(words, onKeep = { confirming = false }, onAct = { confirming = false; actions.onStopTeam(team.id) })
        }
    }
}

@Composable
private fun MemberRow(w: Words, m: TeamMember) {
    Row(Modifier.fillMaxWidth().testTag("team-member-${m.id}"), horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.Top) {
        Box(Modifier.size(MemberCircle).clip(CircleShape).background(Mts.Surface200).then(if (m.working) Modifier.border(2.dp, Mts.BrandGreen, CircleShape) else Modifier).clearAndSetSemantics {}, contentAlignment = Alignment.Center) {
            Text(TeamWords.initials(m), style = HqType.Caption, color = Mts.Ink)
        }
        Column(Modifier.weight(1f)) {
            val name = m.label.ifBlank { m.purpose }.ifBlank { m.harness }
            Text(if (m.lead) "$name · ${w.s(R.string.teams_lead)}" else name, style = HqType.BodyBold, color = Mts.Ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
            Text(listOf(m.purpose, TeamWords.state(w, m)).filter { it.isNotBlank() }.joinToString(" · "), style = HqType.Caption, color = if (m.waiting) Mts.BrandBlue else Mts.InkMuted)
            if (m.line.isNotBlank()) Text(w.s(R.string.teams_member_said, m.line), style = HqType.BodySm, color = Mts.Ink)
            if (m.next.isNotBlank()) Text(w.s(R.string.teams_member_next, m.next), style = HqType.Caption, color = Mts.InkMuted)
        }
    }
}
