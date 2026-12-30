package online.agenthq.home

import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp

internal object Tokens {
    val Ground = Palette.surface000
    val Panel = Palette.surface100
    val Ink = Palette.ink
    val Muted = Palette.inkMuted
    val Hairline = Palette.hairline
    val BrandBlue = Palette.brandBlue
    val BrandGreen = Palette.brandGreen
    val MarkGround = Palette.markGround
    val Waiting = Palette.warn
    val Indigo = Palette.brandIndigo
    val Green = Palette.brandGreen

    /** Clear Sans, the website font: the one family for all launcher text. */
    val Font = FontFamily(
        Font(R.font.clearsans_regular, FontWeight.Normal),
        Font(R.font.clearsans_bold, FontWeight.Bold),
    )

    val SmallRadius = 12.dp
    val LargeRadius = 20.dp
    val TouchTarget = 48.dp
    val Inset = 12.dp
    val Gap = 8.dp
    val Indicator = 6.dp
    val TodayIndicator = 4.dp
    val PanelBorder = 1.dp
    val ActingSlot = TouchTarget
    val AppIcon = 44.dp
    val DockIcon = 36.dp
    val TileHeight = 72.dp
    val MenuWidth = 232.dp
    val SwipeDistance = 32.dp

    /** As wide as a column of text and buttons goes, so an eye and a thumb need not cross a tablet. */
    val ReadingWidth = 720.dp
    /** From this width Today has room for what needs the owner beside everything else. */
    val TwoColumnsFrom = 840.dp
    /** The least room a name takes in the list of all apps; a wider screen lists them in more columns. */
    val AppColumn = 240.dp
    const val PanelOpacity = 0.84f
}
