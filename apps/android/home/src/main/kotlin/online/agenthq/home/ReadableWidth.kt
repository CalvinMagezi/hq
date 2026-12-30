package online.agenthq.home

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.ui.Modifier

/** The whole width of a phone, and a centred column on anything wider. */
internal fun Modifier.readableWidth(): Modifier =
    fillMaxWidth().wrapContentWidth().widthIn(max = Tokens.ReadingWidth).fillMaxWidth()
