package example.hq.spike.ui.settings

import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.background
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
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
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.LockboxAccess
import example.hq.spike.data.LockboxCaller
import example.hq.spike.data.LockboxItem
import example.hq.spike.data.LockboxState
import example.hq.spike.data.LockboxUse
import example.hq.spike.ui.helpers.OutlineButton
import example.hq.spike.ui.inbox.DangerButton
import example.hq.spike.ui.inbox.PrimaryButton
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.shell.rememberWords
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import java.time.Instant

private const val USES_SHOWN = 5

/** What every sheet of the Lockbox is given. */
internal class SheetScope(val box: LockboxState, val busy: Boolean, val error: String?, val now: Instant, val actions: LockboxActions, val onSheet: (LockboxSheet?) -> Unit)

/** How far one agent may go with one tool. Nothing changes until "Done". */
@Composable
internal fun LevelSheet(s: SheetScope, item: LockboxItem, caller: LockboxCaller, from: LockboxSheet) {
    val level = LockboxLevels.of(s.box, caller, item.name, s.now)
    var picked by remember(item.name, caller.who) { mutableStateOf(level) }
    val w = rememberWords()
    val ends = LockboxFacts.endsAt(w, s.box, caller, item.name, s.now)
    // Null on one that ends already, until the owner says otherwise: "Done" then leaves its end as it is.
    val first = if (ends == null) LockboxLevels.Lasts.Always else null
    var lasts by remember(item.name, caller.who) { mutableStateOf(first) }
    val back = { s.onSheet(from) }
    LockboxSheetFrame(
        stringResource(R.string.lockbox_level_title, caller.name, item.label), "lockbox-level", s.error, back, mark = { AgentMark(caller) },
        buttons = {
            PrimaryButton(stringResource(R.string.lockbox_done), Modifier.fillMaxWidth().testTag("lockbox-done"), enabled = !s.busy, busy = s.busy) {
                val to = picked
                if (to == null || (to == level && lasts == first)) back()
                else s.actions.onLevel(caller, to, item.name, from, if (to == LockboxAccess.Off) null else LockboxLevels.seconds(lasts ?: LockboxLevels.Lasts.Always, s.now))
            }
        },
    ) {
        Said(stringResource(R.string.lockbox_level_question))
        if (level == null && picked == null) Said(stringResource(R.string.lockbox_level_unset_body), Mts.Ink)
        LockboxLevels.choices(caller, item.isKey).forEach { l ->
            Choice(l, l == picked, if (l == LockboxAccess.Act && item.isKey) R.string.lockbox_level_key_act_body else lookOf(l).body, !s.busy) {
                picked = l
                if (lasts == null && l != level) lasts = LockboxLevels.Lasts.Always
            }
        }
        // Above "For how long?": at the foot it sat behind "Done" on a small screen.
        val company = LockboxLevels.company(caller.name)
        Said(if (company == null) stringResource(R.string.lockbox_level_goes_to_maker) else stringResource(R.string.lockbox_level_goes_to, caller.name, company))
        val to = picked
        if (to != null && to != LockboxAccess.Off) HowLong(s, caller, item.name, to, ends, lasts) { lasts = it }
    }
}

private val LASTS = listOf(
    LockboxLevels.Lasts.Always to R.string.lockbox_for_always, LockboxLevels.Lasts.Hour to R.string.lockbox_for_hour,
    LockboxLevels.Lasts.Today to R.string.lockbox_for_today, LockboxLevels.Lasts.Week to R.string.lockbox_for_week,
)

/** How long the picked level lasts, and what is left when it is over. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun HowLong(s: SheetScope, caller: LockboxCaller, item: String, picked: LockboxAccess, ends: String?, lasts: LockboxLevels.Lasts?, onPick: (LockboxLevels.Lasts) -> Unit) {
    Said(if (ends != null && lasts == null) stringResource(R.string.lockbox_ends, ends) else stringResource(R.string.lockbox_for_question))
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        LASTS.forEach { (how, word) ->
            val on = how == lasts
            Box(
                Modifier.heightIn(min = 48.dp).clip(CircleShape)
                    .then(if (on) Modifier.background(Mts.Surface200) else Modifier.border(1.dp, Mts.Line, CircleShape))
                    .selectable(selected = on, enabled = !s.busy, role = Role.RadioButton) { onPick(how) }.padding(horizontal = 14.dp).testTag("lasts-${how.name}"),
                contentAlignment = Alignment.Center,
            ) { Text(stringResource(word), style = HqType.BodySmBold, color = Mts.Ink, maxLines = 1) }
        }
    }
    if (lasts != null && lasts != LockboxLevels.Lasts.Always) {
        val left = LockboxLevels.afterEnd(s.box, caller, item, picked, s.now)
        val then = if (left == null) stringResource(R.string.lockbox_after_asks) else stringResource(lookOf(left).word)
        Said(stringResource(R.string.lockbox_after, then))
    }
}

@Composable
private fun Choice(level: LockboxAccess, on: Boolean, body: Int, enabled: Boolean, onPick: () -> Unit) {
    val look = lookOf(level)
    val color = look.color()
    val shape = RoundedCornerShape(12.dp)
    Row(
        Modifier.fillMaxWidth().heightIn(min = 68.dp).clip(shape).border(if (on) 2.dp else 1.dp, if (on) color else Mts.Hairline, shape)
            .selectable(selected = on, enabled = enabled, role = Role.RadioButton, onClick = onPick).padding(horizontal = 14.dp, vertical = 10.dp).testTag("level-${level.wire}"),
        horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(look.icon, null, Modifier.size(22.dp), tint = color)
        Column(Modifier.weight(1f)) {
            Text(stringResource(look.word), style = HqType.BodyBold, color = Mts.Ink)
            Text(stringResource(body), style = HqType.BodySm, color = Mts.InkMuted)
        }
        Box(Modifier.size(22.dp).border(2.dp, if (on) Mts.BrandGreen else Mts.Line, CircleShape), contentAlignment = Alignment.Center) {
            if (on) Box(Modifier.size(12.dp).background(Mts.BrandGreen, CircleShape))
        }
    }
}

/** What used it last, in the words HQ wrote down. */
@Composable
private fun Uses(uses: List<LockboxUse>, now: Instant, title: (LockboxUse) -> String) {
    val w = rememberWords()
    var all by remember { mutableStateOf(false) }
    val more = uses.size - USES_SHOWN
    Head(stringResource(R.string.lockbox_last_used))
    if (uses.isEmpty()) Said(stringResource(R.string.lockbox_not_used))
    else Lines(if (all) uses else uses.take(USES_SHOWN), framed = true) { LockboxLine(title(it), LockboxFacts.useLine(w, it, now)) }
    if (more > 0) {
        val label = if (all) stringResource(R.string.lockbox_uses_fewer) else stringResource(R.string.lockbox_uses_more, more)
        OutlineButton(label, Modifier.fillMaxWidth().testTag("lockbox-uses-more")) { all = !all }
    }
}

/** One tool or key: who may use it, what used it, and turning it off or taking it out. [fresh]: its sign-in was finished a moment ago. */
@Composable
internal fun ToolSheet(s: SheetScope, item: LockboxItem, fresh: Boolean) {
    val me = LockboxSheet.Item(item.name, fresh)
    val w = rememberWords()
    LockboxSheetFrame(item.label, "lockbox-tool-sheet", s.error, { s.onSheet(null) }, mark = { ToolMark(item.label, signOf(item)) }, buttons = {
        ItemButtons(s, item, if (item.isKey) R.string.lockbox_remove else R.string.lockbox_disconnect, if (item.isKey) R.string.lockbox_remove_yes else R.string.lockbox_disconnect_yes) {
            if (item.signIn) OutlineButton(stringResource(R.string.lockbox_google_again), Modifier.fillMaxWidth(), enabled = !s.busy) {
                s.onSheet(
                    when {
                        item.isGoogle -> LockboxSheet.Google(item.name)
                        item.isGitHub -> LockboxSheet.GitHub(item.name)
                        else -> LockboxSheet.Tool(item.name)
                    },
                )
            }
        }
    }) {
        if (fresh) Connected(item.label)
        Said(stringResource(R.string.lockbox_only_to, item.sites.joinToString(", ")))
        if (!item.on) Said(stringResource(R.string.lockbox_off), Mts.Amber)
        Head(stringResource(R.string.lockbox_may_use))
        Lines(listOf(null) + s.box.callers, framed = true) { c ->
            if (c == null) LockboxLine(stringResource(R.string.note_who_hq), stringResource(R.string.lockbox_hq_asks), mark = { HqMark() }) { Said(stringResource(R.string.lockbox_always)) }
            else LockboxLine(c.name, mark = { AgentMark(c) }) {
                LevelChip(LockboxLevels.of(s.box, c, item.name, s.now), c.name, item.label, !s.busy, LockboxFacts.endsAt(w, s.box, c, item.name, s.now)) { s.onSheet(LockboxSheet.Level(item.name, c.who, me)) }
            }
        }
        Uses(s.box.uses.filter { it.item == item.name }, s.now) { u -> s.box.callers.firstOrNull { LockboxFacts.usedAs(it.who) == u.who }?.name ?: u.who }
    }
}

@Composable
private fun Connected(label: String) {
    val shape = RoundedCornerShape(12.dp)
    Row(
        Modifier.fillMaxWidth().clip(shape).border(1.dp, Mts.BrandGreen, shape).padding(horizontal = 16.dp, vertical = 14.dp).semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite },
        horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(HqIcons.Check, null, Modifier.size(22.dp), tint = Mts.BrandGreen)
        Column(Modifier.weight(1f)) {
            Text(stringResource(R.string.lockbox_connected, label), style = HqType.BodyBold, color = Mts.Ink)
            Text(stringResource(R.string.lockbox_connected_body), style = HqType.BodySm, color = Mts.InkMuted)
        }
    }
}

/** Turning an item off or taking it out. Taking it out asks once more, since what is gone has to be typed or signed in again. */
@Composable
private fun ItemButtons(s: SheetScope, item: LockboxItem, remove: Int, removeYes: Int, more: @Composable () -> Unit = {}) {
    var removing by remember(item.name) { mutableStateOf(false) }
    if (!removing) more()
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        if (removing) {
            OutlineButton(stringResource(R.string.spend_cancel), Modifier.weight(1f), enabled = !s.busy) { removing = false }
            DangerButton(stringResource(removeYes), Modifier.weight(1f), enabled = !s.busy, busy = s.busy) { s.actions.onRemove(item.name) }
        } else {
            OutlineButton(stringResource(if (item.on) R.string.lockbox_switch_off else R.string.lockbox_switch_on), Modifier.weight(1f), enabled = !s.busy) { s.actions.onSwitch(item.name, !item.on) }
            OutlineButton(stringResource(remove), Modifier.weight(1f), enabled = !s.busy, color = Mts.DangerText) { removing = true }
        }
    }
}

/** One website login: whose it is, where it may be typed, and turning it on, off or taking it out. */
@Composable
internal fun LoginSheet(s: SheetScope, item: LockboxItem) {
    LockboxSheetFrame(item.label, "lockbox-login-sheet", s.error, { s.onSheet(null) }, mark = { ToolMark(item.label, signOf(item)) }, buttons = { ItemButtons(s, item, R.string.lockbox_remove, R.string.lockbox_remove_yes) }) {
        if (item.account.isNotEmpty()) Said(item.account, Mts.Ink, HqType.Body)
        Said(stringResource(R.string.lockbox_only_on, item.sites.joinToString(", ")))
        if (!item.on) Said(stringResource(R.string.lockbox_off), Mts.Amber)
        Said(stringResource(R.string.lockbox_logins_intro))
    }
}

/** One agent: every tool and how far it goes there, and one press that shuts it out of all of them. */
@Composable
internal fun AgentSheet(s: SheetScope, caller: LockboxCaller) {
    val tools = LockboxLevels.tools(s.box)
    val me = LockboxSheet.Agent(caller.who)
    val w = rememberWords()
    val shutOut = tools.all { LockboxLevels.of(s.box, caller, it.name, s.now) == LockboxAccess.Off }
    LockboxSheetFrame(caller.name, "lockbox-agent-sheet", s.error, { s.onSheet(null) }, mark = { AgentMark(caller) }, buttons = {
        if (!shutOut) OutlineButton(stringResource(R.string.lockbox_agent_stop, caller.name), Modifier.fillMaxWidth(), enabled = !s.busy, color = Mts.DangerText) { s.actions.onLevel(caller, LockboxAccess.Off, null, me, null) }
    }) {
        Head(stringResource(R.string.lockbox_agent_in_tools))
        if (tools.isEmpty()) Said(stringResource(R.string.lockbox_tools_empty))
        else Lines(tools, framed = true) { i ->
            LockboxLine(i.label, if (i.on) null else stringResource(R.string.lockbox_off), warn = true, mark = { ToolMark(i.label, signOf(i)) }) {
                LevelChip(LockboxLevels.of(s.box, caller, i.name, s.now), caller.name, i.label, !s.busy, LockboxFacts.endsAt(w, s.box, caller, i.name, s.now)) { s.onSheet(LockboxSheet.Level(i.name, caller.who, me)) }
            }
        }
        Head(stringResource(R.string.lockbox_tab_logins))
        Lines(listOf(Unit), framed = true) {
            LockboxLine(stringResource(R.string.lockbox_agent_logins), stringResource(R.string.lockbox_agent_logins_body), mark = { Icon(HqIcons.Lock, null, Modifier.size(22.dp), tint = Mts.InkMuted) })
        }
        Uses(s.box.uses.filter { it.who == LockboxFacts.usedAs(caller.who) }, s.now) { s.box.labelOf(it.item) }
    }
}
