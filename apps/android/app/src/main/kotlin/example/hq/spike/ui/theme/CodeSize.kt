package example.hq.spike.ui.theme

import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * The size for a big code the person reads off one screen and types into another (pairing digits, the sign-in code). It follows
 * the phone's text size up to [maxScale] and then stops, because a six-digit code in wide letter spacing no longer fits one line
 * at the largest setting, and a code broken across two lines is easy to misread. Everything around it still scales fully.
 */
@Composable
fun codeSize(size: Int, maxScale: Float = 1.3f): TextUnit {
    val density = LocalDensity.current
    return with(density) { (size.dp.toSp().value * minOf(density.fontScale, maxScale)).sp }
}
