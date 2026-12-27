package example.hq.spike.ui.shell

import androidx.compose.ui.graphics.Color
import example.hq.spike.R
import example.hq.spike.ui.theme.Mts
import example.hq.spike.ui.usage.LineTone
import example.hq.spike.ui.usage.UsageLine

/** The words and rules of the Chat head: the usage line, and the narrow phone's More menu. */
object ChatHead {
    /** Under this width the head's buttons fold into one More menu (boards N-R-340-Chat and N-R-390-Chat). */
    const val NARROW_BELOW_DP = 360

    fun narrow(widthDp: Int): Boolean = widthDp < NARROW_BELOW_DP

    /** The colours of the usage line: green dot and quiet text when all is well, amber when close to a limit or something needs fixing, red past it. */
    fun dot(tone: LineTone): Color = when (tone) { LineTone.Good -> Mts.BrandGreen; LineTone.Warn -> Mts.Amber; LineTone.Danger -> Mts.Danger }

    fun text(tone: LineTone): Color = when (tone) { LineTone.Good -> Mts.InkMuted; LineTone.Warn -> Mts.Amber; LineTone.Danger -> Mts.Danger }

    /** What a tap on the usage line says it does, for TalkBack. */
    fun usageWords(w: Words, line: UsageLine): String = w.s(R.string.usage_head_open, line.text)
}
