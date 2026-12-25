package example.hq.spike.ui.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.HqServices
import example.hq.spike.data.HqUnavailable
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** What a settings card shows now. */
private sealed interface CardState {
    data object Loading : CardState
    /** HQ could not be read, or has no such card. */
    data object Unreadable : CardState
    /** The card with its current values; [said] is a short line under it, [busy] while a tap is on its way. */
    data class Shown(val card: SettingsCard, val said: Int? = null, val busy: Boolean = false) : CardState
    /** A change was made: the one line it collapses to, with Undo when there is one. */
    data class Done(val card: SettingsCard, val summary: String, val undo: CardUndo?, val busy: Boolean = false, val said: Int? = null) : CardState
}

private val CardShape = RoundedCornerShape(16.dp)
private val ChoiceShape = RoundedCornerShape(20.dp)

/**
 * A settings card under a reply. It reads the card from HQ every time it is drawn, so an old card shows what is true now. A tap changes
 * exactly one row and is the owner's approval; the card then collapses to one line with Undo. A row that moved on since the card was
 * read is refused by HQ, and the card shows itself again as it is.
 */
@Composable
fun SettingsCardHost(id: String, onOpenLink: (String) -> Unit, modifier: Modifier = Modifier) {
    // The signature is drawn, not picked from rows, so it has a card of its own.
    if (id == SignaturePad.CARD) return SignatureCardHost(modifier)
    val context = LocalContext.current
    val client = remember { HqServices.get(context).client }
    val scope = rememberCoroutineScope()
    // A card drawn before starts from what it showed, so scrolling back to it does not flash "Loading" and move the list.
    var state by remember(id) { mutableStateOf<CardState>(SettingsCards.known.last(id)?.let { CardState.Shown(it) } ?: CardState.Loading) }

    val device = remember(id) { if (DeviceCards.isDevice(id)) deviceCalendar(context) else null }

    suspend fun read(said: Int? = null) {
        state = try {
            val card = if (device != null) withContext(Dispatchers.IO) { device.read() } else SettingsCards.parse(client.json(SettingsCards.path(id)))
            card?.let { SettingsCards.known.put(id, it); CardState.Shown(it, said) } ?: CardState.Unreadable
        } catch (e: HqUnavailable) {
            CardState.Unreadable
        }
    }
    LaunchedEffect(id) { if (SettingsCards.known.fresh(id) == null) read() }

    fun change(card: SettingsCard, key: String, value: Any?, expect: Any?, undoing: Boolean) {
        scope.launch {
            state = when (val s = state) {
                is CardState.Shown -> s.copy(busy = true, said = null)
                is CardState.Done -> s.copy(busy = true, said = null)
                else -> s
            }
            try {
                val applied = if (device != null) {
                    withContext(Dispatchers.IO) { device.apply(key, value, expect) }
                } else {
                    SettingsCards.parseApplied(client.postJson(SettingsCards.path(id), SettingsCards.changeBody(key, value, expect)))
                }
                applied?.let { SettingsCards.known.put(id, it.card) }
                state = when {
                    applied == null -> failedChange(state, card)
                    undoing -> CardState.Shown(applied.card)
                    else -> CardState.Done(applied.card, applied.summary, applied.undo)
                }
            } catch (e: HqUnavailable) {
                if (e.status == HTTP_CONFLICT) read(R.string.settings_card_moved_on)
                else state = failedChange(state, card)
            } catch (e: CardConflict) {
                read(R.string.settings_card_moved_on)
            }
        }
    }

    Column(modifier.fillMaxWidth().clip(CardShape).background(Mts.Surface200).border(1.dp, Mts.Hairline, CardShape).padding(horizontal = 16.dp, vertical = 8.dp)) {
        when (val s = state) {
            CardState.Loading -> CardLine(stringResource(R.string.settings_card_loading))
            // A card that could not be read offers another try, so a weak link does not leave it dead until the reply is scrolled away and back.
            CardState.Unreadable -> example.hq.spike.ui.shell.NotAnsweringLine(stringResource(R.string.settings_card_unreadable), { state = CardState.Loading; scope.launch { read() } })
            is CardState.Shown -> CardBody(s.card, s.said, s.busy, onOpenLink) { row, value -> change(s.card, row.key, value, row.value, false) }
            is CardState.Done -> {
                DoneLine(s.summary, s.undo != null && !s.busy, onUndo = { s.undo?.let { u -> change(s.card, u.key, u.value, u.expect, true) } })
                if (SettingsCards.staysOpen(s.card)) {
                    CardBody(s.card, s.said, s.busy, onOpenLink) { row, value -> change(s.card, row.key, value, row.value, false) }
                } else s.said?.let { CardLine(stringResource(it)) }
            }
        }
    }
}

private const val HTTP_CONFLICT = 409

/**
 * What a card shows when HQ could not take a tap. A card that had collapsed to its line keeps that line and its Undo, so one
 * dropped request does not take the way back with it; a card still open is shown as it was, with the failure said.
 */
private fun failedChange(now: CardState, card: SettingsCard): CardState =
    if (now is CardState.Done) now.copy(busy = false, said = R.string.settings_card_change_failed) else CardState.Shown(card, R.string.settings_card_change_failed)

/** The calendar card, on the phone's own calendars and the choice the calendar settings page keeps. */
private fun deviceCalendar(context: android.content.Context): DeviceCards.Calendar {
    val app = context.applicationContext
    val prefs = example.hq.spike.calendar.CalendarPrefs(app)
    val words = CalendarWords(
        title = app.getString(R.string.settings_card_calendar_title),
        row = app.getString(R.string.settings_card_calendar_row),
        noAccess = app.getString(R.string.settings_card_calendar_no_access),
        none = app.getString(R.string.settings_card_calendar_none),
        saving = { name -> app.getString(R.string.settings_card_calendar_saving, name) },
    )
    return DeviceCards.Calendar(example.hq.spike.calendar.AndroidCalendarStore(app), { prefs.get() }, { prefs.setPreferred(it) }, words)
}

@Composable
private fun CardLine(text: String) {
    Text(text, style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(vertical = 12.dp))
}

/** "Model: Sonnet 5.5   Undo": what the card collapses to. */
@Composable
private fun DoneLine(summary: String, canUndo: Boolean, onUndo: () -> Unit) {
    Row(Modifier.fillMaxWidth().heightIn(min = 48.dp), horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
        Icon(HqIcons.Check, null, Modifier.size(16.dp), tint = Mts.BrandGreen)
        Text(summary, style = HqType.BodySmBold, color = Mts.Ink, modifier = Modifier.weight(1f))
        if (canUndo) {
            Text(
                stringResource(R.string.settings_card_undo),
                style = HqType.BodySmBold,
                color = Mts.BrandBlue,
                modifier = Modifier.defaultMinSize(minWidth = 48.dp, minHeight = 48.dp).clickable(role = Role.Button, onClick = onUndo).padding(horizontal = 8.dp, vertical = 14.dp),
            )
        }
    }
}

@Composable
private fun CardBody(card: SettingsCard, said: Int?, busy: Boolean, onOpenLink: (String) -> Unit, onChange: (CardRow, Any?) -> Unit) {
    Text(card.title, style = HqType.BodyBold, color = Mts.Ink, modifier = Modifier.padding(top = 8.dp, bottom = 4.dp))
    card.note?.let { Text(it, style = HqType.Caption, color = Mts.InkMuted, modifier = Modifier.padding(bottom = 4.dp)) }
    card.rows.forEach { row -> CardRowView(row, busy) { value -> onChange(row, value) } }
    said?.let { Text(stringResource(it), style = HqType.Caption, color = Mts.InkMuted, modifier = Modifier.padding(vertical = 4.dp)) }
    if (SettingsCards.openable(card.more)) {
        Text(
            stringResource(R.string.settings_card_more),
            style = HqType.BodySmBold,
            color = Mts.BrandBlue,
            modifier = Modifier.defaultMinSize(minHeight = 48.dp).clickable(role = Role.Button) { onOpenLink(card.more) }.padding(top = 14.dp),
        )
    }
}

@Composable
private fun CardRowView(row: CardRow, busy: Boolean, onChange: (Any?) -> Unit) {
    when (val control = row.control) {
        // The whole row is the switch, so a screen reader says what it sets together with its state.
        CardControl.Switch -> Row(
            Modifier.fillMaxWidth().heightIn(min = 56.dp).toggleable(value = row.value == true, enabled = !busy, role = Role.Switch, onValueChange = { on -> onChange(on) }),
            horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f).padding(vertical = 6.dp)) {
                Text(row.label, style = HqType.BodySmBold, color = Mts.Ink)
                row.detail?.let { Text(it, style = HqType.Caption, color = Mts.InkMuted) }
            }
            Switch(
                checked = row.value == true,
                onCheckedChange = null,
                colors = SwitchDefaults.colors(
                    checkedTrackColor = Mts.BrandGreen,
                    checkedThumbColor = Mts.OnGreen,
                    checkedBorderColor = Mts.BrandGreen,
                    uncheckedTrackColor = Mts.Surface200,
                    uncheckedThumbColor = Mts.Line,
                    uncheckedBorderColor = Mts.Line,
                ),
            )
        }
        is CardControl.Choice -> Column(Modifier.fillMaxWidth().padding(vertical = 6.dp)) {
            Text(row.label, style = HqType.BodySmBold, color = Mts.Ink)
            row.detail?.let { Text(it, style = HqType.Caption, color = Mts.InkMuted) }
            ChoiceChips(control, row.value, busy, onChange)
        }
        is CardControl.Stepper -> StepperRow(row, control, busy, onChange)
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ChoiceChips(control: CardControl.Choice, value: Any?, busy: Boolean, onChange: (Any?) -> Unit) {
    FlowRow(Modifier.fillMaxWidth().padding(top = 6.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        control.options.forEach { option ->
            val selected = option.value == value
            Row(
                Modifier.heightIn(min = 48.dp).clip(ChoiceShape).background(if (selected) Mts.Surface100 else Mts.Surface200)
                    .border(if (selected) 2.dp else 1.dp, if (selected) Mts.BrandGreen else Mts.Line, ChoiceShape)
                    .selectable(selected = selected, enabled = !busy, role = Role.RadioButton) { if (!selected) onChange(option.value) }
                    .padding(horizontal = 14.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (selected) Icon(HqIcons.Check, null, Modifier.size(16.dp), tint = Mts.BrandGreen)
                Text(option.label, style = if (selected) HqType.BodySmBold else HqType.BodySm, color = Mts.Ink, modifier = Modifier.padding(start = if (selected) 6.dp else 0.dp))
            }
        }
    }
}

@Composable
private fun StepperRow(row: CardRow, control: CardControl.Stepper, busy: Boolean, onChange: (Any?) -> Unit) {
    val now = (row.value as? Int) ?: control.min
    Row(Modifier.fillMaxWidth().heightIn(min = 56.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f).padding(vertical = 6.dp)) {
            Text(row.label, style = HqType.BodySmBold, color = Mts.Ink)
            row.detail?.let { Text(it, style = HqType.Caption, color = Mts.InkMuted) }
        }
        StepButton("−", stringResource(R.string.settings_card_less) + " " + row.label, !busy && SettingsCards.canStep(control, now, false)) { onChange(SettingsCards.stepped(control, now, false)) }
        Text(stringResource(R.string.settings_card_amount, now, control.unit), style = HqType.BodySmBold, color = Mts.Ink)
        StepButton("+", stringResource(R.string.settings_card_more_of) + " " + row.label, !busy && SettingsCards.canStep(control, now, true)) { onChange(SettingsCards.stepped(control, now, true)) }
    }
}

@Composable
private fun StepButton(glyph: String, description: String, enabled: Boolean, onClick: () -> Unit) {
    Row(
        Modifier.size(48.dp).clip(ChoiceShape).background(Mts.Surface100).border(1.dp, if (enabled) Mts.Line else Mts.Hairline, ChoiceShape)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick).semantics { contentDescription = description },
        horizontalArrangement = Arrangement.Center,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(glyph, style = HqType.BodyBold, color = if (enabled) Mts.Ink else Mts.Line)
    }
}
