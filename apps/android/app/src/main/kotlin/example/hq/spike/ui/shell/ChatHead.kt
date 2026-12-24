package example.hq.spike.ui.shell

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import example.hq.spike.ui.usage.LineTone
import example.hq.spike.ui.usage.UsageLine

/** True while the Needs-you layer is open over the Chat; the thread then shows a stub where a request is waiting there. */
val LocalNeedsLayerOpen = staticCompositionLocalOf { false }

/** The words and rules of the Chat head: the Needs-you pill, its short form on a narrow phone, and the count on the Chat tab. */
object ChatHead {
    /** Under this width the pill drops its words and shows only the count (boards N-R-340-Chat and N-R-390-Chat). */
    const val NARROW_BELOW_DP = 360

    fun narrow(widthDp: Int): Boolean = widthDp < NARROW_BELOW_DP

    /**
     * Large text takes the room a narrow phone does not have, so the pill gives up its words there too and the status beside it stays whole.
     * It does the same whenever HQ is not connected: "Starting HQ" or "Not connected" matters more then, and is longer.
     */
    fun shortPill(widthDp: Int, fontScale: Float, connected: Boolean = true): Boolean = !connected || narrow((widthDp / fontScale).toInt())

    /** "2 need you", "1 needs you"; null when nothing waits, because then there is no pill. */
    fun pillWords(w: Words, needs: Int): String? = if (needs <= 0) null else w.n(R.plurals.chat_needs_pill, needs, Counts.badge(needs))

    /** What the pill shows: the words, or only the count on a narrow phone. */
    fun pillText(w: Words, needs: Int, narrow: Boolean): String? = if (narrow && needs > 0) Counts.badge(needs) else pillWords(w, needs)

    /** The Chat tab's count: shown in the Vault and on the list of topics, where the pill is not on screen; never in a chat or the layer. */
    fun tabCount(current: Place, needs: Int, topicOpen: Boolean = false): Int = if (current == Place.Notes || (current == Place.Topics && !topicOpen)) needs.coerceAtLeast(0) else 0

    /** What TalkBack says for the Chat tab: its name, and how many requests wait when a count shows. */
    fun tabWords(w: Words, label: String, count: Int): String = pillWords(w, count)?.let { w.s(R.string.nav_chat_needs, it) } ?: label

    /** The place the head and the bar treat as current: the Needs-you layer sits over the chat it was opened from ([under]), which stays selected beneath it. */
    fun headPlace(current: Place, under: Place = Place.Chat): Place = if (current == Place.Inbox) under else current

    /** The colours of the usage line: green dot and quiet text when all is well, amber when close to a limit or something needs fixing, red past it. */
    fun dot(tone: LineTone): Color = when (tone) { LineTone.Good -> Mts.BrandGreen; LineTone.Warn -> Mts.Amber; LineTone.Danger -> Mts.Danger }

    fun text(tone: LineTone): Color = when (tone) { LineTone.Good -> Mts.InkMuted; LineTone.Warn -> Mts.Amber; LineTone.Danger -> Mts.Danger }

    /** What a tap on the usage line says it does, for TalkBack. */
    fun usageWords(w: Words, line: UsageLine): String = w.s(R.string.usage_head_open, line.text)
}

/** "2 need you" in a 44 dp pill with an amber ring; on a narrow phone only the count. Tapping it opens Needs you. */
@Composable
fun NeedsPill(needs: Int, narrow: Boolean, onClick: () -> Unit, modifier: Modifier = Modifier) {
    val w = rememberWords()
    val full = ChatHead.pillWords(w, needs) ?: return
    val shown = ChatHead.pillText(w, needs, narrow) ?: return
    Row(
        modifier.heightIn(min = 44.dp).clip(CircleShape).border(1.dp, Mts.Amber, CircleShape)
            .clickable(role = Role.Button, onClick = onClick).padding(horizontal = if (narrow) 12.dp else 14.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        androidx.compose.foundation.layout.Box(Modifier.size(8.dp).background(Mts.Amber, CircleShape))
        // The short form still says the whole sentence to TalkBack.
        Text(shown, Modifier.semantics { contentDescription = full }, style = HqType.BodySmBold, color = Mts.Ink, maxLines = 1)
    }
}
