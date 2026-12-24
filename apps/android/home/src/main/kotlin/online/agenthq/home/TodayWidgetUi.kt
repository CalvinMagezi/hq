package online.agenthq.home

import android.content.Context
import android.content.Intent
import android.provider.CalendarContract
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.sp
import java.time.Instant
import java.time.ZoneId

private val WidgetHeadingSize = 16.sp
private val WidgetBodySize = 14.sp
private val WidgetDetailSize = 12.sp
private const val APPROVAL_WHOLE_LINES = 6

@Composable
internal fun TodayWidgetGroup(
    rows: TodayWidgetRows,
    pendingApprovalId: String?,
    noAnswer: Boolean,
    nowMs: Long,
    onApprovalVerdict: (String, ApprovalVerdict) -> Unit,
    onAskChoice: (String, String) -> Unit,
    onOpenAsks: () -> Unit,
    onOpenNote: (String) -> Unit,
    onOpenVault: () -> Unit,
    onOpenHelper: (String?) -> Unit,
    onOpenCalendar: () -> Unit,
) {
    if (!rows.hasContent) return
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(Tokens.Gap)) {
        if (rows.approvalCount > 0 || rows.approvals.isNotEmpty() || rows.approvalFailed) {
            ApprovalsWidget(rows, pendingApprovalId, noAnswer, onApprovalVerdict, onOpenAsks)
        }
        if (rows.asks.isNotEmpty()) AsksWidget(rows.asks, pendingApprovalId, onAskChoice, onOpenAsks)
        if (rows.helpers.isNotEmpty()) RunningHelpersWidget(rows.helpers, onOpenHelper)
        rows.taskLine?.let { TaskLine(it) }
        if (rows.vault.isNotEmpty()) RecentVaultWidget(rows.vault, onOpenNote, onOpenVault)
        if (rows.calendar.isNotEmpty()) CalendarWidget(rows.calendar, nowMs, onOpenCalendar)
    }
}

@Composable
private fun ApprovalsWidget(
    rows: TodayWidgetRows,
    pendingApprovalId: String?,
    noAnswer: Boolean,
    onVerdict: (String, ApprovalVerdict) -> Unit,
    onOpen: () -> Unit,
) {
    // An amber edge means something is waiting on the owner.
    WidgetCard(stringResource(R.string.widget_approvals), edge = Tokens.Waiting) {
        if (rows.approvalCount > 0) {
            WidgetDetail(pluralStringResource(R.plurals.panel_pending_count, rows.approvalCount, rows.approvalCount))
        }
        if (rows.approvals.isNotEmpty()) {
            Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(Tokens.Gap)) {
                rows.approvals.forEach { row ->
                    ApprovalRowView(row, pending = pendingApprovalId == row.id, onVerdict = onVerdict, onOpen = onOpen)
                }
            }
        }
        if (rows.approvalFailed) WidgetDetail(stringResource(R.string.widget_approval_failed), Tokens.Waiting)
        else if (noAnswer) WidgetDetail(stringResource(R.string.widget_no_answer), Tokens.Waiting)
    }
}

@Composable
private fun ApprovalRowView(row: ApprovalWidgetRow, pending: Boolean, onVerdict: (String, ApprovalVerdict) -> Unit, onOpen: () -> Unit) {
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(Tokens.Gap)) {
        BasicText(
            row.helper,
            style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Ink, fontSize = WidgetBodySize),
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        BasicText(
            row.summary,
            style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Muted, fontSize = WidgetDetailSize),
            maxLines = if (row.reach != null) APPROVAL_WHOLE_LINES else 2,
            overflow = TextOverflow.Ellipsis,
        )
        if (pending) {
            WidgetDetail(stringResource(R.string.widget_pending), Tokens.Muted)
        } else {
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(Tokens.Gap),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                // HQ decides what this card may offer; a card it did not judge keeps Approve and Deny.
                if (row.reach == null || row.reach == "allow") {
                    VerdictButton(stringResource(R.string.widget_approve), accept = true) { onVerdict(row.id, ApprovalVerdict.Approve) }
                }
                if (row.reach != "open") {
                    VerdictButton(stringResource(R.string.widget_deny), accept = false) { onVerdict(row.id, ApprovalVerdict.Deny) }
                }
                if (row.reach == "decline" || row.reach == "open") {
                    VerdictButton(stringResource(R.string.widget_ask_open), accept = false, neutral = true) { onOpen() }
                }
            }
        }
    }
}

@Composable
private fun AsksWidget(asks: List<AskWidgetRow>, pendingId: String?, onChoice: (String, String) -> Unit, onOpen: () -> Unit) {
    WidgetCard(stringResource(R.string.widget_asks), onHeaderClick = onOpen, edge = Tokens.Waiting) {
        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(Tokens.Gap)) {
            asks.forEach { row ->
                BasicText(
                    row.title,
                    style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Ink, fontSize = WidgetBodySize),
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                if (pendingId == row.id) {
                    WidgetDetail(stringResource(R.string.widget_pending), Tokens.Muted)
                } else {
                    Row(
                        Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(Tokens.Gap),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        if (row.choices.isEmpty()) {
                            VerdictButton(stringResource(R.string.widget_ask_open), accept = true, onClick = onOpen)
                        } else {
                            row.choices.forEach { choice -> VerdictButton(choice.label, accept = true) { onChoice(row.id, choice.id) } }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun RowScope.VerdictButton(label: String, accept: Boolean, neutral: Boolean = false, onClick: () -> Unit) {
    val shape = RoundedCornerShape(Tokens.SmallRadius)
    val border = if (neutral) Tokens.Muted else if (accept) Tokens.Green else Tokens.Waiting
    Box(
        Modifier.weight(1f).heightIn(min = Tokens.TouchTarget).clip(shape)
            .background(Tokens.Panel.copy(alpha = Tokens.PanelOpacity))
            .border(Tokens.PanelBorder, border, shape)
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = Tokens.Inset),
        contentAlignment = Alignment.Center,
    ) {
        BasicText(
            label,
            Modifier.padding(vertical = Tokens.Gap / 2),
            TextStyle(fontFamily = Tokens.Font, color = Tokens.Ink, fontSize = WidgetBodySize, textAlign = TextAlign.Center),
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun RunningHelpersWidget(helpers: List<HelperWidgetRow>, onOpenHelper: (String?) -> Unit) {
    WidgetCard(stringResource(R.string.widget_running_helpers)) {
        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(Tokens.Gap)) {
            helpers.forEach { HelperRowView(it, onOpenHelper) }
        }
    }
}

@Composable
private fun HelperRowView(row: HelperWidgetRow, onOpenHelper: (String?) -> Unit) {
    val status = stringResource(row.state.label)
    Row(
        Modifier.fillMaxWidth().heightIn(min = Tokens.TouchTarget)
            .clip(RoundedCornerShape(Tokens.SmallRadius))
            .clickable(role = Role.Button) { onOpenHelper(row.id) }
            .padding(vertical = Tokens.Gap / 2),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(Tokens.Gap),
    ) {
        Box(
            Modifier.size(Tokens.Gap).background(row.state.color, CircleShape)
                .semantics { contentDescription = status },
        )
        Column(Modifier.weight(1f)) {
            BasicText(
                row.label,
                style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Ink, fontSize = WidgetBodySize),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            val detail = listOfNotNull(row.harness?.takeIf { it != row.label }, row.quota).joinToString(" · ")
            if (detail.isNotEmpty()) {
                BasicText(
                    detail,
                    style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Muted, fontSize = WidgetDetailSize),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            row.taskTitle?.let { task ->
                BasicText(
                    task,
                    style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Muted, fontSize = WidgetDetailSize),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
private fun TaskLine(row: TaskWidgetRow) {
    val running = pluralStringResource(R.plurals.widget_tasks_running, row.running, row.running)
    val text = row.activeTitle?.let { stringResource(R.string.widget_tasks_line, running, it) } ?: running
    BasicText(
        text,
        Modifier.fillMaxWidth().padding(horizontal = Tokens.Inset, vertical = Tokens.Gap),
        style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Muted, fontSize = WidgetDetailSize),
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
    )
}

@Composable
private fun RecentVaultWidget(rows: List<VaultWidgetRow>, onOpenNote: (String) -> Unit, onOpenVault: () -> Unit) {
    WidgetCard(stringResource(R.string.widget_recent_vault), onHeaderClick = onOpenVault) {
        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(Tokens.Gap)) {
            rows.forEach { row ->
                val age = vaultAge(row.ageMinutes)
                Column(
                    Modifier.fillMaxWidth().heightIn(min = Tokens.TouchTarget)
                        .clip(RoundedCornerShape(Tokens.SmallRadius))
                        .clickable(role = Role.Button) { onOpenNote(row.path) }
                        .padding(vertical = Tokens.Gap / 2),
                    verticalArrangement = Arrangement.Center,
                ) {
                    BasicText(
                        row.title,
                        style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Ink, fontSize = WidgetBodySize),
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    val detail = listOfNotNull(row.folder.takeIf { it.isNotBlank() }, age).joinToString(" · ")
                    if (detail.isNotEmpty()) {
                        BasicText(
                            detail,
                            style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Muted, fontSize = WidgetDetailSize),
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun vaultAge(ageMinutes: Long?): String? = when {
    ageMinutes == null -> null
    ageMinutes < 1 -> stringResource(R.string.vault_age_now)
    ageMinutes < 60 -> stringResource(R.string.vault_age_minutes, ageMinutes)
    ageMinutes < 60 * 24 -> stringResource(R.string.vault_age_hours, ageMinutes / 60)
    else -> stringResource(R.string.vault_age_days, ageMinutes / (60 * 24))
}

@Composable
private fun CalendarWidget(rows: List<CalendarWidgetRow>, nowMs: Long, onOpenCalendar: () -> Unit) {
    WidgetCard(stringResource(R.string.widget_calendar)) {
        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(Tokens.Gap)) {
            rows.forEach { row ->
                Row(
                    Modifier.fillMaxWidth().heightIn(min = Tokens.TouchTarget)
                        .clip(RoundedCornerShape(Tokens.SmallRadius))
                        .clickable(role = Role.Button, onClick = onOpenCalendar)
                        .padding(vertical = Tokens.Gap / 2),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(Tokens.Gap),
                ) {
                    BasicText(
                        calendarTime(row, nowMs),
                        style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Muted, fontSize = WidgetDetailSize),
                        maxLines = 1,
                    )
                    BasicText(
                        row.title,
                        Modifier.weight(1f),
                        style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Ink, fontSize = WidgetBodySize),
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}

@Composable
internal fun calendarTime(row: CalendarWidgetRow, nowMs: Long): String {
    if (row.allDay) return stringResource(R.string.calendar_all_day)
    val zone = ZoneId.systemDefault()
    val start = Instant.ofEpochMilli(row.startMs).atZone(zone)
    val today = Instant.ofEpochMilli(nowMs).atZone(zone).toLocalDate()
    val time = LocalContext.current.timeOfDay(row.startMs)
    return if (start.toLocalDate() == today.plusDays(1)) stringResource(R.string.calendar_tomorrow, time) else time
}

@Composable
private fun WidgetCard(
    title: String,
    onHeaderClick: (() -> Unit)? = null,
    edge: androidx.compose.ui.graphics.Color = Tokens.Hairline,
    content: @Composable ColumnScope.() -> Unit,
) {
    val shape = RoundedCornerShape(Tokens.LargeRadius)
    val headingStyle = TextStyle(fontFamily = Tokens.Font, color = Tokens.Ink, fontSize = WidgetHeadingSize)
    Column(
        Modifier.fillMaxWidth().clip(shape).background(Tokens.Panel.copy(alpha = Tokens.PanelOpacity))
            .border(Tokens.PanelBorder, edge, shape)
            .heightIn(min = Tokens.TouchTarget),
    ) {
        // A heading that can be tapped is as tall as a finger. Its own room stands in for the padding, so all cards line up.
        val tap = if (onHeaderClick == null) Modifier.padding(top = Tokens.Inset, bottom = Tokens.Gap)
            else Modifier.clickable(role = Role.Button, onClick = onHeaderClick).heightIn(min = Tokens.TouchTarget)
        Box(Modifier.fillMaxWidth().then(tap).padding(horizontal = Tokens.Inset), contentAlignment = Alignment.CenterStart) {
            BasicText(title, Modifier.semantics { heading() }, headingStyle)
        }
        Column(
            Modifier.fillMaxWidth().padding(start = Tokens.Inset, end = Tokens.Inset, bottom = Tokens.Inset),
            verticalArrangement = Arrangement.spacedBy(Tokens.Gap),
            content = content,
        )
    }
}

@Composable
private fun WidgetDetail(text: String, color: androidx.compose.ui.graphics.Color = Tokens.Muted) {
    BasicText(text, style = TextStyle(fontFamily = Tokens.Font, color = color, fontSize = WidgetDetailSize))
}

@Composable
internal fun TodayWidgetToggles(visibility: TodayWidgetVisibility, toggle: (TodayWidget) -> Unit) {
    TodayWidget.entries.forEach { widget ->
        val shown = visibility.shows(widget)
        val shape = CircleShape
        Box(
            Modifier.clip(shape).background(Tokens.Panel)
                .border(Tokens.PanelBorder, if (shown) Tokens.BrandBlue else Tokens.Hairline, shape)
                .sizeIn(minWidth = Tokens.TouchTarget, minHeight = Tokens.TouchTarget)
                .toggleable(value = shown, role = Role.Switch) { toggle(widget) }
                .padding(horizontal = Tokens.Inset),
            contentAlignment = Alignment.Center,
        ) {
            BasicText(stringResource(widget.label), style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Ink, fontSize = WidgetBodySize))
        }
    }
}

internal fun Context.sendApprovalVerdict(id: String, verdict: ApprovalVerdict): Boolean = runCatching {
    val message = approvalBroadcast(id, verdict)
    val intent = Intent(message.action).setPackage(message.targetPackage)
    intent.putExtra(APPROVAL_ID_EXTRA, message.extras.getValue(APPROVAL_ID_EXTRA))
    intent.putExtra(APPROVAL_VERDICT_EXTRA, message.extras.getValue(APPROVAL_VERDICT_EXTRA))
    sendBroadcast(intent)
}.isSuccess

internal fun Context.sendAskChoice(id: String, optionId: String): Boolean = runCatching {
    val message = askBroadcast(id, optionId)
    val intent = Intent(message.action).setPackage(message.targetPackage)
    intent.putExtra(APPROVAL_ID_EXTRA, message.extras.getValue(APPROVAL_ID_EXTRA))
    intent.putExtra(ASK_OPTION_EXTRA, message.extras.getValue(ASK_OPTION_EXTRA))
    sendBroadcast(intent)
}.isSuccess

internal fun Context.openCalendarApp(): Boolean {
    val category = runCatching {
        startActivity(Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_APP_CALENDAR).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    }.isSuccess
    if (category) return true
    return runCatching {
        startActivity(Intent(Intent.ACTION_VIEW, CalendarContract.CONTENT_URI).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    }.isSuccess
}
