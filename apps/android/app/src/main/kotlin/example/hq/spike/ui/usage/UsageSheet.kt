package example.hq.spike.ui.usage

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import example.hq.spike.R
import example.hq.spike.ui.chat.SheetFrame
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.shell.rememberWords
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

private val Small = HqType.Caption.copy(fontSize = 13.sp, lineHeight = 18.sp)
private val Figure = HqType.BodyBold.copy(fontSize = 18.sp, lineHeight = 24.sp)

/** Above this text size the three spent figures stack, one to a row, so none is cut. */
private const val STACK_FROM_SCALE = 1.3f

/** What the usage sheet and the More menu say, read from the last answers of the usage routes; null until one has come. */
@Composable
fun rememberUsageDetail(snapshot: UsageSnapshot?): UsageDetail? {
    val w = rememberWords()
    return remember(snapshot, w) { snapshot?.let { UsageSheetWords.detail(w, it) } }
}

/**
 * The usage sheet over the Chat: which service and model answer, what is left, what was spent today, this week and this month,
 * the daily limit with where it stands, and the two places to change either. A tap on the usage line in the Chat head opens it.
 * A row with no figure behind it is not drawn.
 */
@Composable
fun UsageSheet(detail: UsageDetail, onSpending: () -> Unit, onService: () -> Unit, onClose: () -> Unit) {
    val title = stringResource(R.string.usage_sheet_title)
    SheetFrame(onClose, top = null) {
        Column(
            Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()).padding(start = 16.dp, end = 16.dp, bottom = 16.dp)
                .semantics { paneTitle = title }.testTag("usage-sheet"),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Who(detail)
            detail.status?.let { Text(it, style = HqType.BodySm, color = Mts.InkMuted) }
            detail.localNote?.let { Text(it, style = HqType.BodySm, color = Mts.InkMuted) }
            if (detail.windows.isNotEmpty()) AllowanceWindows(detail.windows)
            if (detail.spent.isNotEmpty()) Spent(detail.spent, detail.spentNote)
            detail.limit?.let { Limit(it) }
            if (detail.models.isNotEmpty()) ModelTokens(detail.models)
            Column {
                detail.planUsageUrl?.let { url ->
                    val browser = LocalUriHandler.current
                    LinkRow(stringResource(R.string.usage_sheet_plan_link)) { runCatching { browser.openUri(url) } }
                }
                LinkRow(stringResource(R.string.row_spending), onSpending)
                LinkRow(stringResource(R.string.usage_sheet_service), onService)
            }
        }
    }
}

/** The service and model on the left, what is left on it on the right. */
@Composable
private fun Who(d: UsageDetail) {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Box(Modifier.size(40.dp).background(Mts.Surface200, CircleShape), contentAlignment = Alignment.Center) {
            Icon(HqIcons.Spark, null, Modifier.size(20.dp), tint = Mts.Ink)
        }
        Column(Modifier.weight(1f)) {
            Text(d.provider, style = HqType.BodyBold, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
            d.model?.let { Text(it, style = Small, color = Mts.InkMuted, maxLines = 1, overflow = TextOverflow.Ellipsis) }
        }
        d.left?.let { left ->
            Column(horizontalAlignment = Alignment.End) {
                Text(left, style = HqType.H2, color = Mts.Ink, maxLines = 1)
                d.leftWords?.let { Text(it, style = Small, color = Mts.InkMuted) }
            }
        }
    }
}

/** The tokens each model used, the heaviest first. */
@Composable
private fun ModelTokens(rows: List<ModelTokensRow>) {
    Column(verticalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.testTag("usage-models")) {
        Text(stringResource(R.string.usage_models_title).uppercase(), style = HqType.Group, color = Mts.InkMuted)
        rows.forEach { row ->
            Column {
                Text(row.model, style = HqType.BodySmBold, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(row.line, style = Small, color = Mts.InkMuted)
            }
        }
        Text(stringResource(R.string.usage_sheet_record), style = Small, color = Mts.InkMuted)
    }
}

/** Today, this week and this month side by side, or one under the other when the text is large. */
@Composable
private fun Spent(figures: List<SpentFigure>, note: String?) {
    val stack = LocalDensity.current.fontScale >= STACK_FROM_SCALE
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(stringResource(R.string.usage_sheet_spent).uppercase(), style = HqType.Group, color = Mts.InkMuted)
        if (stack) {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) { figures.forEach { Tile(it, Modifier.fillMaxWidth(), across = true) } }
        } else {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) { figures.forEach { Tile(it, Modifier.weight(1f), across = false) } }
        }
        note?.let { Text(it, style = Small, color = Mts.InkMuted) }
    }
}

@Composable
private fun Tile(figure: SpentFigure, modifier: Modifier, across: Boolean) {
    val shape = RoundedCornerShape(12.dp)
    val box = modifier.clip(shape).background(Mts.Surface000, shape).border(1.dp, Mts.Hairline, shape).padding(horizontal = 12.dp, vertical = 10.dp)
    if (across) {
        Row(box, verticalAlignment = Alignment.CenterVertically) {
            Text(figure.label, style = Small, color = Mts.InkMuted, modifier = Modifier.weight(1f))
            Text(figure.amount, style = Figure, color = Mts.Ink)
        }
    } else {
        Column(box) {
            Text(figure.label, style = Small, color = Mts.InkMuted, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(figure.amount, style = Figure, color = Mts.Ink, maxLines = 1)
        }
    }
}

private fun toneColor(tone: LineTone): Color = when (tone) { LineTone.Good -> Mts.BrandGreen; LineTone.Warn -> Mts.Amber; LineTone.Danger -> Mts.Danger }

/** The daily limit: its size and what is used, a bar, where it stands and when it resets. */
@Composable
private fun Limit(l: DailyLimit) {
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(l.title, style = HqType.BodySmBold, color = Mts.Ink, modifier = Modifier.weight(1f))
            Text(l.used, style = Small, color = Mts.InkMuted)
        }
        Box(
            Modifier.fillMaxWidth().height(8.dp).clip(RoundedCornerShape(4.dp)).background(Mts.Surface200)
                .semantics { contentDescription = l.meter; role = Role.Image }.testTag("usage-meter"),
        ) {
            Box(Modifier.fillMaxWidth(l.fraction).fillMaxHeight().background(toneColor(l.tone), RoundedCornerShape(4.dp)))
        }
        Text(l.stand, style = Small, color = if (l.tone == LineTone.Good) Mts.InkMuted else toneColor(l.tone))
        l.reset?.let { Text(it, style = Small, color = Mts.InkMuted) }
    }
}

/** Subscription allowance windows (5 hours, Week, Month), reusing the existing meter tones. */
@Composable
private fun AllowanceWindows(windows: List<WindowRow>) {
    Column(verticalArrangement = Arrangement.spacedBy(10.dp), modifier = Modifier.testTag("usage-windows")) {
        Text(stringResource(R.string.usage_window_heading).uppercase(), style = HqType.Group, color = Mts.InkMuted)
        windows.forEach { win ->
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Row(verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(win.label, style = HqType.BodySmBold, color = Mts.Ink, modifier = Modifier.weight(1f))
                    Text(win.used, style = Small, color = if (win.tone == LineTone.Good) Mts.InkMuted else toneColor(win.tone))
                }
                Box(Modifier.fillMaxWidth().height(8.dp).clip(RoundedCornerShape(4.dp)).background(Mts.Surface200)) {
                    Box(Modifier.fillMaxWidth(win.fraction).fillMaxHeight().background(toneColor(win.tone), RoundedCornerShape(4.dp)))
                }
                win.reset?.let { Text(it, style = Small, color = Mts.InkMuted) }
            }
        }
    }
}

/** One place the sheet leads to, under a hairline. */
@Composable
private fun LinkRow(label: String, onClick: () -> Unit) {
    Box(Modifier.fillMaxWidth().height(1.dp).background(Mts.Hairline))
    Row(
        Modifier.fillMaxWidth().heightIn(min = 56.dp).clickable(role = Role.Button, onClick = onClick).padding(horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Text(label, style = HqType.BodyBold, color = Mts.Ink, modifier = Modifier.weight(1f))
        Icon(HqIcons.ChevronRight, null, Modifier.size(20.dp), tint = Mts.InkMuted)
    }
}
