package online.agenthq.home

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp

internal object Tokens {
    val Ground = Color(0xFF000000)
    val Panel = Color(0xFF231F20)
    val Ink = Color(0xFFFFFFFF)
    val Muted = Color(0xFFD0D2D3)
    val Hairline = Color(0xFF4A4647)
    val BrandBlue = Color(0xFF00ADEE)
    val BrandGreen = Color(0xFF22FF37)
    val MarkGround = Color(0xFF0A0A0F)
    val Waiting = Color(0xFFFFB300)
    val Indigo = Color(0xFF2E3191)
    val Green = Color(0xFF22FF37)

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
    const val PanelOpacity = 0.84f
}
