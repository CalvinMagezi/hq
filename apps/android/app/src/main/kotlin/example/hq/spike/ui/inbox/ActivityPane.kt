package example.hq.spike.ui.inbox

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.rememberScrollState
import androidx.compose.ui.platform.testTag
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import example.hq.spike.R
import example.hq.spike.ui.helpers.OutlineButton
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.shell.rememberWords
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.asHeading
import example.hq.spike.ui.theme.Mts

private val Small = HqType.Caption.copy(fontSize = 13.sp, lineHeight = 18.sp)

/** Updates | Done in the Inbox's history: one switch, two ways to look at it. */
@Composable
internal fun ActivitySwitch(ui: InboxUi, onTab: (InboxTab) -> Unit) {
    val label = stringResource(R.string.activity_switch_label)
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp).clip(RoundedCornerShape(12.dp)).background(Mts.Surface200).padding(3.dp).semantics { contentDescription = label },
        horizontalArrangement = Arrangement.spacedBy(3.dp),
    ) {
        for ((tab, name) in listOf(InboxTab.Updates to R.string.inbox_tab_updates, InboxTab.Done to R.string.inbox_tab_done)) {
            val on = ui.tab == tab
            Box(
                Modifier.weight(1f).heightIn(min = 40.dp).clip(RoundedCornerShape(10.dp)).background(if (on) Mts.Surface000 else Mts.Surface200)
                    .selectable(selected = on, role = Role.Tab, onClick = { if (!on) onTab(tab) }),
                contentAlignment = Alignment.Center,
            ) {
                Text(stringResource(name), style = HqType.BodySmBold, color = if (on) Mts.Ink else Mts.InkMuted, maxLines = 1)
            }
        }
    }
}

/** All, Tasks, Helpers and HQ above the Updates list, each with how many updates it holds and only while it holds any; the one that is on is filled with ink, never green. */
@Composable
internal fun UpdateChips(updates: List<InboxCard>, on: UpdateFilter, onPick: (UpdateFilter) -> Unit) {
    val w = rememberWords()
    val counts = UpdateKinds.counts(updates)
    val group = stringResource(R.string.tasks_show)
    val shown = UpdateKinds.chips(counts, on)
    if (shown.isEmpty()) return
    Row(
        Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp, vertical = 2.dp).semantics { contentDescription = group }.testTag("update-chips"),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        shown.forEach { f ->
            val picked = f == on
            Box(
                Modifier.heightIn(min = 48.dp).clip(CircleShape).then(if (picked) Modifier.background(Mts.Ink) else Modifier.border(1.dp, Mts.Line, CircleShape))
                    .selectable(selected = picked, role = Role.Tab, onClick = { if (!picked) onPick(f) }).padding(horizontal = 14.dp),
                contentAlignment = Alignment.Center,
            ) { Text(f.label(w, counts[f] ?: 0), style = HqType.BodySmBold, color = if (picked) Mts.Surface000 else Mts.Ink, maxLines = 1) }
        }
    }
}

/**
 * What was decided, and what is kept with it: the entries by day, the sites HQ reads without asking (each can be removed), the
 * requests HQ stopped waiting on (folded, with Restore and Restore all), and one way to empty the list.
 */
@Composable
internal fun DoneFeed(ui: InboxUi, actions: InboxActions, onSeeAllowed: () -> Unit = {}) {
    val decided = ActivityWords.decided(ui.done)
    val gone = ActivityWords.gone(ui.done)
    var goneOpen by rememberSaveable { mutableStateOf(false) }
    LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (ui.unanswered) item(key = "unanswered") { example.hq.spike.ui.shell.NotAnsweringLine(stringResource(R.string.inbox_tab_offline_line), actions.onRefresh) }
        else if (decided.isEmpty() && gone.isEmpty() && ui.sites.isEmpty()) item(key = "none") { Text(stringResource(R.string.inbox_nothing_decided_yet), style = HqType.BodySm, color = Mts.InkMuted) }
        decided.groupBy { InboxWords.dayLabel(it.createdAt) }.forEach { (day, entries) ->
            item(key = "d-$day") { Text(day.uppercase(), style = HqType.Group.copy(letterSpacing = 0.06.em), color = Mts.InkMuted, modifier = Modifier.asHeading().padding(top = 8.dp)) }
            item(key = "l-$day") { DoneList(entries, actions, ui.restoring) }
        }
        if (ui.sites.isNotEmpty()) item(key = "sites") { TrustedSites(ui.sites, actions.onForgetSite) }
        item(key = "allowed") {
            Box(Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.Button, onClick = onSeeAllowed), contentAlignment = Alignment.CenterStart) {
                Text(stringResource(R.string.access_see_all), style = HqType.BodySmBold, color = Mts.BrandBlue)
            }
        }
        if (gone.isNotEmpty()) item(key = "gone") { GoneFold(gone, goneOpen, { goneOpen = !goneOpen }, ui.restoring, actions) }
        if (ActivityWords.canClear(ui.done)) item(key = "clear") {
            Box(Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.Button, onClick = actions.onClearDone), contentAlignment = Alignment.Center) {
                Text(stringResource(R.string.inbox_clear_done), style = HqType.BodySmBold, color = Mts.InkMuted)
            }
        }
    }
}

/** "Sites HQ reads without asking": what the person allowed in three chats or more, each with Remove, which makes HQ ask again. */
@Composable
private fun TrustedSites(sites: List<String>, onForget: (String) -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    Column(Modifier.fillMaxWidth().clip(shape).background(Mts.Surface100).padding(vertical = 12.dp)) {
        Text(stringResource(R.string.sites_trusted_title), style = HqType.BodyBold, color = Mts.Ink, modifier = Modifier.padding(horizontal = 16.dp))
        Text(stringResource(R.string.sites_trusted_body), style = Small, color = Mts.InkMuted, modifier = Modifier.padding(start = 16.dp, top = 2.dp, end = 16.dp, bottom = 4.dp))
        sites.forEach { site ->
            Row(Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(site, style = HqType.BodyBold, color = Mts.Ink, modifier = Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
                OutlineButton(stringResource(R.string.sites_trusted_remove)) { onForget(site) }
            }
        }
    }
}

/** "No longer waiting · N": requests HQ moved out of Needs you by itself, kept 30 days, folded until opened. */
@Composable
private fun GoneFold(gone: List<DoneEntry>, open: Boolean, onToggle: () -> Unit, restoring: Set<String>, actions: InboxActions) {
    val shape = RoundedCornerShape(12.dp)
    Column(Modifier.fillMaxWidth().clip(shape).background(Mts.Surface100).border(1.dp, Mts.Hairline, shape)) {
        val title = stringResource(R.string.inbox_gone_title, gone.size)
        Row(Modifier.fillMaxWidth().heightIn(min = 56.dp).clickable(role = Role.Button, onClick = onToggle).padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(title, style = HqType.BodyBold, color = Mts.Ink)
                Text(stringResource(R.string.inbox_gone_line), style = Small, color = Mts.InkMuted)
            }
            Icon(if (open) HqIcons.ChevronUp else HqIcons.ChevronDown, null, Modifier.size(20.dp), tint = Mts.InkMuted)
        }
        if (open) {
            gone.forEach { e ->
                Row(Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(horizontal = 16.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Column(Modifier.weight(1f)) {
                        Text(e.title, style = HqType.BodyBold, color = Mts.Ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
                        e.note?.let { Text(stringResource(R.string.inbox_cleared_by_hq, it), style = Small, color = Mts.InkMuted, maxLines = 3, overflow = TextOverflow.Ellipsis) }
                        Text(InboxWords.clock(e.createdAt), style = Small, color = Mts.InkMuted)
                    }
                    OutlineButton(stringResource(R.string.inbox_gone_restore), enabled = e.id !in restoring) { actions.onRestore(e) }
                }
            }
            if (gone.size > 1) Box(Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 12.dp)) {
                OutlineButton(stringResource(R.string.inbox_gone_restore_all, gone.size), Modifier.fillMaxWidth(), enabled = gone.none { it.id in restoring }) { actions.onRestoreAll() }
            }
        }
    }
}
