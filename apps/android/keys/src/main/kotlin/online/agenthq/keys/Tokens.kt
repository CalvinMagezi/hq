package online.agenthq.keys

import androidx.compose.ui.unit.dp

internal object Tokens {
    val Ground = Palette.surface000
    val Panel = Palette.surface100
    val Ink = Palette.ink
    val Muted = Palette.inkMuted
    val BrandBlue = Palette.brandBlue
    val BrandGreen = Palette.brandGreen

    val SmallRadius = 12.dp
    val TouchTarget = 48.dp
    val KeyHeight = 54.dp
    /** A tablet has the room, and is typed on with whole hands. */
    val TabletKeyHeight = 60.dp
    /** As wide as the words above the keys and the clipboard go, so an eye need not cross a tablet. */
    val ReadingWidth = 720.dp
    /** A number pad as wide as a tablet is a stretch for one thumb. */
    val PadWidth = 480.dp
    /** For a phone on its side, where the screen is short. */
    val CompactTouchTarget = 40.dp
    val CompactKeyHeight = 34.dp
    /** Half the gap between two keys. */
    val KeyInset = 2.dp
    val Inset = 12.dp
    val Gap = 8.dp
}
