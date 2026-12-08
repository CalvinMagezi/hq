package example.hq.spike.ui.theme

import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier

/**
 * Keeps content off the left and right edges that a notch or a side navigation bar covers once the phone is turned on its side.
 * Zero in portrait. The top and bottom are left to the status bar, the navigation bar and the keyboard, which the screens already
 * handle themselves, so this takes only the horizontal part and leaves the rest for them.
 */
@Composable
fun Modifier.sideSafe(): Modifier =
    windowInsetsPadding(WindowInsets.displayCutout.union(WindowInsets.navigationBars).only(WindowInsetsSides.Horizontal))
