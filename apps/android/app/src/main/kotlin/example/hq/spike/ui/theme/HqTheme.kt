package example.hq.spike.ui.theme

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.unit.sp
import example.hq.spike.R

/** The MTS dark tokens from the design (hq-ui.css), by the design's own names. The values are in apps/tokens/tokens.yaml. */
object Mts {
    val Surface000 = Palette.surface000
    val Surface100 = Palette.surface100
    val Surface200 = Palette.surface200
    val Ink = Palette.ink
    val InkMuted = Palette.inkMuted
    val Line = Palette.line
    val Hairline = Palette.hairline
    val BrandBlue = Palette.brandBlue
    val BrandGreen = Palette.brandGreen
    val OnGreen = Palette.onGreen
    val Amber = Palette.warn
    val Danger = Palette.danger
    val DangerHover = Palette.dangerHover
    val OnDanger = Palette.onDanger
    val DangerText = Danger
    val LauncherGround = Palette.markGround
    val BrandIndigo = Palette.brandIndigo
    /** Undo on the snackbar; the design uses it outside the MTS set. */
    val UndoBlue = Palette.snackAction
}

val ClearSans = FontFamily(
    Font(R.font.clearsans_regular, FontWeight.Normal),
    Font(R.font.clearsans_bold, FontWeight.Bold),
)

private val CenteredLine = LineHeightStyle(LineHeightStyle.Alignment.Center, LineHeightStyle.Trim.None)

private fun style(size: Int, line: Int, weight: FontWeight) = TextStyle(
    fontFamily = ClearSans, fontSize = size.sp, lineHeight = line.sp, fontWeight = weight, lineHeightStyle = CenteredLine,
)

/** Text styles named for where the design uses them, written as size / line height. */
object HqType {
    val Body = style(16, 24, FontWeight.Normal)
    val BodySm = style(14, 20, FontWeight.Normal)
    val BodyBold = style(16, 24, FontWeight.Bold)
    val Caption = style(12, 16, FontWeight.Normal)
    val ScreenTitle = style(18, 24, FontWeight.Bold)
    val NavLabel = style(12, 16, FontWeight.Bold)
    val Badge = style(11, 16, FontWeight.Bold)
    val BodySmBold = style(14, 20, FontWeight.Bold)
    val ToolLine = style(13, 16, FontWeight.Bold)
    val H2 = style(22, 28, FontWeight.Bold)
    val ChipTitle = style(15, 20, FontWeight.Bold)
    val Group = style(13, 16, FontWeight.Bold)
}

@Composable
fun HqTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = darkColorScheme(
            primary = Mts.BrandGreen, onPrimary = Mts.OnGreen,
            background = Mts.Surface000, onBackground = Mts.Ink,
            surface = Mts.Surface100, onSurface = Mts.Ink,
            surfaceVariant = Mts.Surface200, onSurfaceVariant = Mts.InkMuted,
            outline = Mts.Line, outlineVariant = Mts.Hairline, error = Mts.Danger, onError = Mts.OnDanger,
        ),
        content = content,
    )
}
