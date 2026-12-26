package example.hq.spike.ui.settings

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import example.hq.spike.R
import example.hq.spike.data.HqServices
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.SandboxGrant
import example.hq.spike.data.approvalRules
import example.hq.spike.data.removeApprovalRule
import example.hq.spike.data.revokeSandboxGrant
import example.hq.spike.data.sandboxGrantRules
import example.hq.spike.data.sandboxGrantSummary
import example.hq.spike.data.sandboxGrants
import example.hq.spike.ui.helpers.OutlineButton
import example.hq.spike.ui.inbox.SandboxGrantWords
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.shell.rememberWords
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import java.time.Instant
import kotlinx.coroutines.launch

private val Small = HqType.Caption.copy(fontSize = 13.sp, lineHeight = 18.sp)

/**
 * What HQ and its helpers may do without asking, in one place: the week's three numbers, the sites HQ reads without asking, the standing
 * rules, what is allowed right now (each with Revoke), and the history. It reads the same answers the weekly summary line did, and the
 * trusted-sites list the Safety page used to hold.
 */
@Composable
internal fun AccessPage(ui: SettingsUi, actions: SettingsActions) {
    val context = LocalContext.current
    val client = remember { HqServices.get(context).client }
    val scope = rememberCoroutineScope()
    var data by remember { mutableStateOf(AccessData()) }
    var revoking by remember { mutableStateOf<String?>(null) }
    var revokeFailed by remember { mutableStateOf(false) }
    var learned by remember { mutableStateOf<LearnedRulesState>(LearnedRulesState.Loading) }
    var removingRule by remember { mutableStateOf<Long?>(null) }
    var ruleRemoveFailed by remember { mutableStateOf(false) }

    // A failed read keeps the last good list out of sight: the page says it does not know, never "none".
    suspend fun loadLearned() {
        learned = try { LearnedRulesState.Loaded(client.approvalRules()) } catch (e: HqUnavailable) { LearnedRulesState.Failed }
    }
    suspend fun load() {
        val summary = try { client.sandboxGrantSummary(AccessWords.DAYS) } catch (e: HqUnavailable) { null }
        val rules = try { client.sandboxGrantRules() } catch (e: HqUnavailable) { null }
        val grants = try { client.sandboxGrants() } catch (e: HqUnavailable) { null }
        data = AccessData(summary ?: data.summary, rules ?: data.rules, grants ?: data.grants, loaded = true, failed = rules == null || grants == null)
    }
    LaunchedEffect(Unit) { load(); loadLearned() }

    val scroller = rememberSectionScroller(ui, actions.onSectionConsumed)
    AccessContent(
        data = data, sites = ui.trustedSites, revokingId = revoking, revokeFailed = revokeFailed,
        onRevoke = { id ->
            if (revoking == null) scope.launch {
                revoking = id
                revokeFailed = false
                try { client.revokeSandboxGrant(id); load() } catch (e: HqUnavailable) { revokeFailed = true }
                revoking = null
            }
        },
        onForgetSite = actions.onForgetSite, onRetry = { scope.launch { load(); loadLearned() } }, scroller = scroller,
        learned = learned, removingRule = removingRule, ruleRemoveFailed = ruleRemoveFailed,
        onRemoveRule = { id ->
            if (removingRule == null) scope.launch {
                removingRule = id
                ruleRemoveFailed = false
                // Only a confirmed removal reads as removed; a failure says so, and the list is read again so it shows what HQ holds.
                try { client.removeApprovalRule(id) } catch (e: HqUnavailable) { ruleRemoveFailed = true }
                loadLearned()
                removingRule = null
            }
        },
    )
}

/** The Access page drawn from what was read; tested without a server. */
@Composable
internal fun AccessContent(
    data: AccessData, sites: List<String>, revokingId: String?, revokeFailed: Boolean, onRevoke: (String) -> Unit, onForgetSite: (String) -> Unit,
    onRetry: () -> Unit = {}, now: Instant = Instant.now(), scroller: SectionScroller? = null,
    learned: LearnedRulesState = LearnedRulesState.Loading, removingRule: Long? = null, ruleRemoveFailed: Boolean = false, onRemoveRule: (Long) -> Unit = {},
) {
    val w = rememberWords()
    val rules = data.rules?.let(AccessWords::liveRules)
    val nowGrants = data.grants?.let(AccessWords::allowedNow)
    val past = data.grants?.let(AccessWords::history)
    // What stands in for a list HQ has not given: it is on its way, or HQ could not say. Never "none".
    val unread = stringResource(if (data.loaded) R.string.grants_not_known else R.string.grants_loading)
    var historyOpen by rememberSaveable { mutableStateOf(false) }
    Page(scroller) {
        AccessTiles(AccessWords.tiles(data.summary))
        Text(stringResource(R.string.grants_allowed_intro), style = HqType.BodySm, color = Mts.Ink, modifier = Modifier.padding(start = 16.dp, top = 12.dp, end = 16.dp))
        if (data.failed) {
            Text(stringResource(R.string.grants_load_failed), style = HqType.BodySm, color = Mts.Amber, modifier = Modifier.padding(start = 16.dp, top = 8.dp, end = 16.dp))
            TapRow(onRetry) { Text(stringResource(R.string.settings_try_again), style = HqType.BodyBold, color = Mts.BrandBlue) }
        }
        if (revokeFailed) Text(stringResource(R.string.grants_revoke_failed), style = HqType.BodySm, color = Mts.Amber, modifier = Modifier.padding(start = 16.dp, top = 8.dp, end = 16.dp))

        if (sites.isNotEmpty()) {
            Label(stringResource(R.string.sites_trusted_title), Modifier.sectionTarget(scroller, ScrollTarget.AccessTrustedSites))
            Text(stringResource(R.string.sites_trusted_body), style = Small, color = Mts.InkMuted, modifier = Modifier.padding(horizontal = 20.dp))
            Group {
                sites.forEachIndexed { i, site ->
                    if (i > 0) Divider()
                    Row(Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(horizontal = 16.dp, vertical = 4.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                        Text(site, style = HqType.BodyBold, color = Mts.Ink, modifier = Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
                        OutlineButton(stringResource(R.string.sites_trusted_remove)) { onForgetSite(site) }
                    }
                }
            }
        }

        Label(stringResource(R.string.grants_settings_rules))
        if (rules.isNullOrEmpty()) {
            Text(if (rules == null) unread else stringResource(R.string.grants_settings_rules_empty), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(horizontal = 20.dp))
        } else Group {
            rules.forEachIndexed { i, rule ->
                if (i > 0) Divider()
                val (res, target, resource) = SandboxGrantWords.standingRuleFormat(rule)
                RevokeRow(stringResource(res, target, resource), AccessWords.ruleLine(w, rule, now), rule.id, revokingId, onRevoke, mono = false)
            }
        }

        // One Try again reads everything, so the one above is enough when both reads failed.
        LearnedRulesSection(learned, removingRule, ruleRemoveFailed, onRemoveRule, onRetry.takeUnless { data.failed }, now)

        Label(stringResource(R.string.grants_now_title))
        if (nowGrants.isNullOrEmpty()) {
            Text(if (nowGrants == null) unread else stringResource(R.string.grants_settings_active_empty), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(horizontal = 20.dp))
        } else Group {
            nowGrants.forEachIndexed { i, g ->
                if (i > 0) Divider()
                RevokeRow(g.resource, AccessWords.grantLine(w, g, now), g.id, revokingId, onRevoke, mono = true)
            }
        }

        Label(stringResource(R.string.grants_settings_history))
        if (past.isNullOrEmpty()) {
            Text(if (past == null) unread else stringResource(R.string.grants_settings_history_empty), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(horizontal = 20.dp))
        } else HistoryRow(past, historyOpen, { historyOpen = !historyOpen }, now)
    }
}

/** The pushes HQ may do without asking, learned from the owner's answers, each with Remove. A failed read or remove is said, never shown as none or as gone. */
@Composable
private fun LearnedRulesSection(state: LearnedRulesState, removing: Long?, removeFailed: Boolean, onRemove: (Long) -> Unit, onRetry: (() -> Unit)?, now: Instant) {
    val w = rememberWords()
    Label(stringResource(R.string.rules_learned_title))
    Text(stringResource(R.string.rules_learned_body), style = Small, color = Mts.InkMuted, modifier = Modifier.padding(horizontal = 20.dp))
    if (removeFailed) Text(stringResource(R.string.rules_learned_remove_failed), style = HqType.BodySm, color = Mts.Amber, modifier = Modifier.padding(start = 16.dp, top = 8.dp, end = 16.dp))
    when (state) {
        LearnedRulesState.Loading -> Text(stringResource(R.string.rules_learned_loading), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(horizontal = 20.dp, vertical = 8.dp))
        LearnedRulesState.Failed -> {
            Text(stringResource(R.string.rules_learned_load_failed), style = HqType.BodySm, color = Mts.Amber, modifier = Modifier.padding(start = 16.dp, top = 8.dp, end = 16.dp))
            if (onRetry != null) TapRow(onRetry) { Text(stringResource(R.string.settings_try_again), style = HqType.BodyBold, color = Mts.BrandBlue) }
        }
        is LearnedRulesState.Loaded -> if (state.rules.isEmpty()) {
            Text(stringResource(R.string.rules_learned_empty), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(horizontal = 20.dp, vertical = 8.dp))
        } else Group {
            state.rules.forEachIndexed { i, rule ->
                if (i > 0) Divider()
                Row(Modifier.fillMaxWidth().heightIn(min = 64.dp).padding(horizontal = 16.dp, vertical = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text(rule.destination, style = HqType.BodySmBold.copy(fontFamily = FontFamily.Monospace), color = Mts.Ink)
                        Text(AccessWords.learnedRuleLine(w, rule, now), style = Small, color = Mts.InkMuted)
                    }
                    OutlineButton(
                        label = stringResource(if (removing == rule.id) R.string.rules_learned_removing else R.string.rules_learned_remove),
                        enabled = removing == null, color = Mts.Danger, onClick = { onRemove(rule.id) },
                    )
                }
            }
        }
    }
}

/** The row on the Safety page that opens Access: what HQ may do without asking, and how to take it back. */
@Composable
internal fun AccessRow(onOpen: () -> Unit) {
    Column(Modifier.padding(top = 12.dp)) {
        Group {
            Row(
                Modifier.fillMaxWidth().heightIn(min = 64.dp).clickable(role = Role.Button, onClick = onOpen).padding(horizontal = 16.dp, vertical = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(Modifier.weight(1f)) {
                    Text(stringResource(R.string.grants_timeline_title), style = HqType.BodyBold, color = Mts.Ink)
                    Text(stringResource(R.string.access_row_text), style = Small, color = Mts.InkMuted)
                }
                Icon(HqIcons.ChevronRight, null, Modifier.size(18.dp), tint = Mts.InkMuted)
            }
        }
    }
}

/** Opens the web page that says what helpers and connections did. */
@Composable
internal fun ActivityRow(onOpen: () -> Unit) {
    Column(Modifier.padding(top = 12.dp)) {
        Group {
            Row(
                Modifier.fillMaxWidth().heightIn(min = 64.dp).clickable(role = Role.Button, onClick = onOpen).padding(horizontal = 16.dp, vertical = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(Modifier.weight(1f)) {
                    Text(stringResource(R.string.web_activity), style = HqType.BodyBold, color = Mts.Ink)
                    Text(stringResource(R.string.activity_row_text), style = Small, color = Mts.InkMuted)
                }
                Icon(HqIcons.ChevronRight, null, Modifier.size(18.dp), tint = Mts.InkMuted)
            }
        }
    }
}

/** Opens the web page that shows a computer's screen. */
@Composable
internal fun ScreenRow(onOpen: () -> Unit) {
    Column(Modifier.padding(top = 12.dp)) {
        Group {
            Row(
                Modifier.fillMaxWidth().heightIn(min = 64.dp).clickable(role = Role.Button, onClick = onOpen).padding(horizontal = 16.dp, vertical = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(Modifier.weight(1f)) {
                    Text(stringResource(R.string.web_screen), style = HqType.BodyBold, color = Mts.Ink)
                    Text(stringResource(R.string.screen_row_text), style = Small, color = Mts.InkMuted)
                }
                Icon(HqIcons.ChevronRight, null, Modifier.size(18.dp), tint = Mts.InkMuted)
            }
        }
    }
}

@Composable
private fun TapRow(onClick: () -> Unit, content: @Composable () -> Unit) {
    Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.Button, onClick = onClick).padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically) { content() }
}

/** Allowed for you, Asked you, Refused: three numbers, each with "In the last 7 days". Nothing is drawn until HQ has answered. */
@Composable
private fun AccessTiles(tiles: List<AccessTile>?) {
    if (tiles == null) return
    Row(Modifier.fillMaxWidth().padding(start = 16.dp, top = 8.dp, end = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        for (t in tiles) {
            Column(Modifier.weight(1f).clip(RoundedCornerShape(12.dp)).background(Mts.Surface100).padding(horizontal = 12.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text("${t.value}", style = HqType.H2, color = Mts.Ink)
                Text(stringResource(t.label), style = HqType.BodySmBold, color = Mts.Ink)
                Text(stringResource(R.string.grants_tile_days), style = Small, color = Mts.InkMuted)
            }
        }
    }
}

/** A standing rule or a live grant: what it allows, the line under it, and Revoke. */
@Composable
private fun RevokeRow(title: String, line: String, id: String, revokingId: String?, onRevoke: (String) -> Unit, mono: Boolean) {
    val busy = revokingId == id
    Row(Modifier.fillMaxWidth().heightIn(min = 64.dp).padding(horizontal = 16.dp, vertical = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text(title, style = if (mono) HqType.BodySmBold.copy(fontFamily = FontFamily.Monospace) else HqType.BodyBold, color = Mts.Ink)
            if (line.isNotBlank()) Text(line, style = Small, color = Mts.InkMuted)
        }
        OutlineButton(
            label = stringResource(if (busy) R.string.grants_revoking else R.string.grants_revoke),
            enabled = revokingId == null, color = Mts.Danger, onClick = { onRevoke(id) },
        )
    }
}

/** The History row: how many past decisions there are, and the list of them when opened. */
@Composable
private fun HistoryRow(past: List<SandboxGrant>, open: Boolean, onToggle: () -> Unit, now: Instant) {
    val w = rememberWords()
    Group {
        Row(
            Modifier.fillMaxWidth().heightIn(min = 56.dp).clickable(role = Role.Button, onClick = onToggle).padding(horizontal = 16.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                pluralStringResource(R.plurals.grants_history_count, past.size, past.size),
                style = HqType.BodyBold, color = Mts.Ink, modifier = Modifier.weight(1f),
            )
            Icon(if (open) HqIcons.ChevronUp else HqIcons.ChevronDown, null, Modifier.size(20.dp), tint = Mts.InkMuted)
        }
        if (open) past.take(HISTORY_SHOWN).forEach { g ->
            Divider()
            Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp)) {
                Text(g.resource, style = HqType.BodySm.copy(fontFamily = FontFamily.Monospace), color = Mts.Ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
                Text(AccessWords.historyLine(w, g, now), style = Small, color = Mts.InkMuted)
            }
        }
    }
}

private const val HISTORY_SHOWN = 20
