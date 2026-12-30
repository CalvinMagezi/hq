package example.hq.spike.ui.settings

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import example.hq.spike.R
import example.hq.spike.data.LockboxAccess
import example.hq.spike.data.LockboxCaller
import example.hq.spike.data.LockboxItem
import example.hq.spike.data.LockboxWho
import example.hq.spike.ui.chat.SheetFrame
import example.hq.spike.ui.chat.blocks.IconAction
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import example.hq.spike.ui.theme.Palette
import example.hq.spike.ui.theme.asHeading

/** A tool's own ground, under a white letter. */
private val TOOL_GROUND = mapOf(
    "google" to Palette.toolGoogle, "todoist" to Palette.toolTodoist, "notion" to Palette.toolNotion, "linear" to Palette.toolLinear,
    "canva" to Palette.toolCanva, "supabase" to Palette.toolSupabase, "github" to Palette.toolGithub, "trello" to Palette.toolTrello,
)
private val APP_GROUND = listOf("claude" to Palette.appClaude, "chatgpt" to Palette.appChatgpt, "openai" to Palette.appChatgpt, "gemini" to Palette.brandIndigo)
private const val GPT = "GPT"
private val WORD = Regex("[a-z]+")

/** The square that stands for a tool: its first letter, or a sign for a key, a website and "another". */
@Composable
internal fun ToolMark(label: String, sign: ImageVector? = null) {
    val shape = RoundedCornerShape(12.dp)
    val word = WORD.find(label.lowercase())?.value
    val ground = if (sign == null) TOOL_GROUND[word] else null
    // Google and GitHub start alike.
    val letters = if (word == "github") "GH" else label.trim().take(1).uppercase()
    Mark(Modifier.clip(shape).background(ground ?: Mts.Surface200).border(1.dp, Mts.Hairline, shape), letters, sign, if (ground == null) Mts.Ink else Color.White)
}

internal fun signOf(item: LockboxItem): ImageVector? = if (item.login) HqIcons.Globe else if (item.isKey) HqIcons.Key else null

/** The round that stands for an app or the helpers. */
@Composable
internal fun AgentMark(caller: LockboxCaller) {
    val app = APP_GROUND.firstOrNull { it.first in caller.name.lowercase() }
    val ground = app?.second
    // Claude and ChatGPT start alike.
    Mark(Modifier.clip(CircleShape).background(ground ?: Mts.Surface200), if (app?.first == "chatgpt") GPT else caller.name.trim().take(1).uppercase(), if (caller.kind == LockboxCaller.Kind.Helpers) HqIcons.Helpers else null, if (ground == null) Mts.Ink else Color.White)
}

@Composable
internal fun HqMark() = Image(painterResource(R.drawable.hq_mark), null, Modifier.size(40.dp).clip(CircleShape))

@Composable
private fun Mark(modifier: Modifier, letters: String, sign: ImageVector?, on: Color) {
    Box(Modifier.size(40.dp).then(modifier).clearAndSetSemantics {}, contentAlignment = Alignment.Center) {
        if (sign != null) Icon(sign, null, Modifier.size(20.dp), tint = on)
        else Text(letters, style = if (letters.length > 1) HqType.NavLabel else HqType.ScreenTitle, color = on)
    }
}

/** How a level looks and reads. Null: the owner has not chosen, so it asks first. */
internal class LevelLook(val icon: ImageVector, val word: Int, val body: Int, val color: @Composable () -> Color)

internal fun lookOf(level: LockboxAccess?): LevelLook = when (level) {
    null -> LevelLook(HqIcons.Minus, R.string.lockbox_level_unset, R.string.lockbox_level_unset_body) { Mts.InkMuted }
    LockboxAccess.Off -> LevelLook(HqIcons.Minus, R.string.lockbox_level_off, R.string.lockbox_level_off_body) { Mts.InkMuted }
    LockboxAccess.Look -> LevelLook(HqIcons.Eye, R.string.lockbox_level_read, R.string.lockbox_level_read_body) { Mts.BrandBlue }
    LockboxAccess.Save -> LevelLook(HqIcons.Download, R.string.lockbox_level_change, R.string.lockbox_level_change_body) { Mts.BrandGreen }
    LockboxAccess.Act -> LevelLook(HqIcons.Send, R.string.lockbox_level_act, R.string.lockbox_level_act_body) { Mts.Amber }
}

/** One agent's level for one tool, and the way to change it. */
@Composable
internal fun LevelChip(level: LockboxAccess?, who: String, tool: String, enabled: Boolean, until: String? = null, onPress: () -> Unit) {
    val look = lookOf(level)
    val word = if (until == null) stringResource(look.word) else stringResource(R.string.lockbox_level_until, stringResource(look.word), until)
    val said = stringResource(R.string.lockbox_level_change_one, who, tool, word)
    val color = look.color()
    Row(
        Modifier.heightIn(min = 48.dp).clip(CircleShape).border(1.dp, if (color == Mts.InkMuted) Mts.Line else color, CircleShape)
            .clickable(enabled = enabled, role = Role.Button, onClick = onPress).padding(horizontal = 14.dp).semantics(mergeDescendants = true) { contentDescription = said },
        horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(look.icon, null, Modifier.size(18.dp), tint = color)
        Text(word, style = HqType.BodySmBold, color = color, maxLines = 1, modifier = Modifier.clearAndSetSemantics {})
    }
}

/**
 * A line in a group: a mark, a name, something under it and something at the end. [warn] colours what is under it,
 * [warning] is a line of its own below that. The whole line is pressed when [onPress] is there.
 */
@Composable
internal fun LockboxLine(
    title: String, under: String? = null, warn: Boolean = false, modifier: Modifier = Modifier, enabled: Boolean = true, onPress: (() -> Unit)? = null,
    mark: (@Composable () -> Unit)? = null, warning: String? = null, end: @Composable () -> Unit = {},
) {
    Row(
        modifier.fillMaxWidth().heightIn(min = 64.dp).then(if (onPress == null) Modifier else Modifier.clickable(enabled = enabled, role = Role.Button, onClick = onPress)).padding(horizontal = 16.dp, vertical = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        mark?.invoke()
        Column(Modifier.weight(1f)) {
            Text(title, style = HqType.BodyBold, color = Mts.Ink)
            if (!under.isNullOrEmpty()) Text(under, style = HqType.BodySm, color = if (warn) Mts.Amber else Mts.InkMuted)
            if (warning != null) Text(warning, style = HqType.BodySm, color = Mts.Amber)
        }
        end()
    }
}

@Composable
internal fun Onward() = Icon(HqIcons.ChevronRight, null, Modifier.size(20.dp), tint = Mts.InkMuted)

/** Lines with a hairline between them, on the page's ground or, [framed], inside a sheet of the same colour. */
@Composable
internal fun <T> Lines(items: List<T>, framed: Boolean = false, line: @Composable (T) -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    Column(Modifier.fillMaxWidth().clip(shape).then(if (framed) Modifier.border(1.dp, Mts.Hairline, shape) else Modifier.background(Mts.Surface100))) {
        items.forEachIndexed { i, it ->
            if (i > 0) Divider()
            line(it)
        }
    }
}

@Composable
internal fun Head(text: String) = Text(text.uppercase(), style = HqType.Group.copy(letterSpacing = 0.8.sp), color = Mts.InkMuted, modifier = Modifier.asHeading().padding(top = 8.dp))

@Composable
internal fun Said(text: String, color: Color = Mts.InkMuted, style: TextStyle = HqType.BodySm, modifier: Modifier = Modifier) = Text(text, style = style, color = color, modifier = modifier)

@Composable
internal fun Tick(words: String, on: Boolean, enabled: Boolean, onChange: (Boolean) -> Unit) {
    val box = RoundedCornerShape(6.dp)
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).toggleable(value = on, enabled = enabled, role = Role.Checkbox, onValueChange = onChange),
        horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(22.dp).clip(box).background(if (on) Mts.BrandGreen else Mts.Surface100).border(2.dp, if (on) Mts.BrandGreen else Mts.Line, box), contentAlignment = Alignment.Center) {
            if (on) Icon(HqIcons.Check, null, Modifier.size(16.dp), tint = Mts.OnGreen)
        }
        Text(words, style = HqType.BodySm, color = Mts.Ink, modifier = Modifier.weight(1f))
    }
}

/** A sheet over the Lockbox: a name, what it says, and its buttons, which stay in reach while the rest scrolls. */
@Composable
internal fun LockboxSheetFrame(title: String, tag: String, error: String?, onClose: () -> Unit, mark: (@Composable () -> Unit)? = null, buttons: @Composable ColumnScope.() -> Unit, content: @Composable ColumnScope.() -> Unit) {
    SheetFrame(onClose, top = null) {
        Row(Modifier.padding(start = 16.dp, end = 4.dp), horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
            mark?.invoke()
            Text(title, style = HqType.H2, color = Mts.Ink, modifier = Modifier.weight(1f).asHeading())
            IconAction(HqIcons.Close, stringResource(R.string.close), iconSize = 24.dp, onClick = onClose)
        }
        Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()).padding(start = 16.dp, top = 8.dp, end = 16.dp).testTag(tag), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            content()
            if (error != null) Said(error, Mts.Amber)
        }
        Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(8.dp), content = buttons)
    }
}

/** "Who may use it" on a sheet that adds something: shown before the sign-in, so nothing is given unseen. A tap goes to the next level. */
@Composable
internal fun LockboxPick(callers: List<LockboxCaller>, tool: String, key: Boolean, picks: Map<LockboxWho, LockboxAccess>, enabled: Boolean, onPick: (Map<LockboxWho, LockboxAccess>) -> Unit) {
    Head(stringResource(R.string.lockbox_may_use))
    Lines(listOf(null) + callers, framed = true) { c ->
        if (c == null) LockboxLine(stringResource(R.string.note_who_hq), stringResource(R.string.lockbox_hq_own_chat), mark = { HqMark() }) { Said(stringResource(R.string.lockbox_always)) }
        else {
            val start = LockboxLevels.start(c, key)
            val level = picks[c.who] ?: start
            LockboxLine(c.name, mark = { AgentMark(c) }) {
                LevelChip(level, c.name, tool, enabled) {
                    // Past the last one it is back at the first, which for a key is "asks first".
                    val all = (if (start == null) listOf(null) else emptyList()) + LockboxLevels.choices(c, key)
                    val next = all[(all.indexOf(level) + 1) % all.size]
                    onPick(if (next == null) picks - c.who else picks + (c.who to next))
                }
            }
        }
    }
    Said(stringResource(R.string.lockbox_may_use_hint))
}
