package example.hq.spike.ui.settings

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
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
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ui.chat.Spinner
import example.hq.spike.ui.chat.blocks.IconAction
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.shell.SheetBackHandler
import example.hq.spike.ui.shell.SheetScrim
import example.hq.spike.ui.shell.rememberSheetDrag
import example.hq.spike.ui.shell.sheetDrag
import example.hq.spike.ui.shell.rememberWords
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import example.hq.spike.ui.usage.UsageWords

/**
 * The one place the owner picks which AI HQ uses: a sheet over Settings that lists the Copilot models HQ can reach
 * (1M-context variants included, as Copilot lists them) and the other AI services already set up. HQ keeps the pick, so every
 * chat and task follows it until it is changed again.
 */
@Composable
internal fun ModelSheetView(sheet: ModelSheet, actions: SettingsActions) {
    val w = rememberWords()
    val shape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp)
    val busy = sheet.picking != null
    val list = sheet.list
    val drag = rememberSheetDrag(actions.onModelClose)
    SheetBackHandler(drag, enabled = !busy)
    Box(Modifier.fillMaxSize()) {
        SheetScrim(drag, strength = SCRIM_ALPHA, enabled = !busy)
        Column(
            Modifier.align(Alignment.BottomCenter).fillMaxWidth().sheetDrag(drag, enabled = !busy).clip(shape).background(Mts.Surface100).clickable(interactionSource = remember { MutableInteractionSource() }, indication = null) {}
                .navigationBarsPadding().padding(start = 16.dp, end = 16.dp, top = 12.dp, bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Box(Modifier.align(Alignment.CenterHorizontally).size(32.dp, 4.dp).clip(RoundedCornerShape(2.dp)).background(Mts.Line))
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(stringResource(if (sheet.background) R.string.settings_background_sheet_title else R.string.settings_model_sheet_title), style = HqType.H2, color = Mts.Ink, modifier = Modifier.weight(1f))
                if (sheet.loading) Spinner(18)
                IconAction(HqIcons.Close, stringResource(R.string.close), iconSize = 24.dp, onClick = actions.onModelClose)
            }
            Text(stringResource(if (sheet.background) R.string.settings_background_note else R.string.settings_model_row_note), style = HqType.BodySm, color = Mts.InkMuted)
            when {
                sheet.offline && sheet.status == 404 -> Text(stringResource(R.string.settings_model_old), style = SmallText, color = Mts.DangerText)
                sheet.offline && sheet.status > 0 -> Text(stringResource(R.string.settings_model_error, sheet.status), style = SmallText, color = Mts.InkMuted)
                sheet.offline -> Text(stringResource(R.string.settings_model_offline), style = SmallText, color = Mts.InkMuted)
                list?.stale == true -> Text(stringResource(R.string.settings_model_stale), style = SmallText, color = Mts.InkMuted)
            }
            sheet.error?.let { Text(it, style = HqType.BodySm, color = Mts.DangerText) }
            Column(Modifier.heightIn(max = 460.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                when {
                    list == null -> Text(stringResource(if (sheet.loading) R.string.settings_model_loading else R.string.settings_model_empty), style = HqType.BodySm, color = Mts.InkMuted)
                    list.isEmpty -> Text(stringResource(R.string.settings_model_empty), style = HqType.BodySm, color = Mts.InkMuted)
                    else -> {
                        val bg = sheet.background
                        // Background mode is a second, independent pick, so a row is on when it is the background model, and "same as the main AI" is the empty pick.
                        if (bg) ModelRow(stringResource(R.string.settings_background_same), "", list.models.none { it.background } && list.others.none { it.background }, sheet.picking == "", !busy && !sheet.offline) { actions.onModelPick("") }
                        if (!bg && list.plan.isNotEmpty()) {
                            Label(stringResource(R.string.settings_model_chatgpt_label))
                            list.plan.forEach { m -> ModelRow(m.name, stringResource(R.string.chatgpt_title), m.active, sheet.picking == m.pickId, !busy && !sheet.offline) { actions.onModelPick(m.pickId) } }
                        }
                        if (list.models.isNotEmpty()) {
                            Label(stringResource(R.string.settings_model_copilot_label))
                            list.byVendor().forEach { (_, models) ->
                                models.forEach { m -> ModelRow(m.name, listOf(ModelWords.detail(w, m), UsageWords.COPILOT).filter { it.isNotEmpty() }.joinToString(" · "), if (bg) m.background else m.active, sheet.picking == m.id, !busy && !sheet.offline) { actions.onModelPick(m.id) } }
                            }
                        }
                        val others = if (bg) list.others else list.mainOthers
                        if (others.isNotEmpty()) {
                            Label(stringResource(R.string.settings_model_other_label))
                            others.forEach { b -> ModelRow(b.model ?: b.backend, ModelWords.detail(b), if (bg) b.background else b.active, sheet.picking == b.backend, !busy && !sheet.offline) { actions.onModelPick(b.backend) } }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun ModelRow(title: String, detail: String, on: Boolean, switching: Boolean, enabled: Boolean, onPick: () -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    Row(
        Modifier.fillMaxWidth().heightIn(min = 56.dp).clip(shape).background(Mts.Surface000).border(1.dp, if (on) Mts.BrandGreen else Mts.Line, shape)
            .selectable(selected = on, enabled = enabled && !on, role = Role.RadioButton, onClick = onPick).padding(horizontal = 16.dp, vertical = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(22.dp).border(2.dp, if (on) Mts.BrandGreen else Mts.Line, CircleShape), contentAlignment = Alignment.Center) {
            if (on) Box(Modifier.size(13.dp).background(Mts.BrandGreen, CircleShape))
        }
        Column(Modifier.weight(1f)) {
            Text(title, style = HqType.BodyBold, color = Mts.Ink)
            if (detail.isNotEmpty()) Text(detail, style = HqType.BodySm, color = Mts.InkMuted)
        }
        if (switching) Spinner(18)
    }
}
