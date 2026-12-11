package example.hq.spike.ui.chat

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue

/**
 * Runs [act] each time [counter] goes up while this is on screen, and never for a count that was already there when it came on screen.
 * The chat counts sends in its view model and the view model outlives the screen: a plain `LaunchedEffect(counter)` would run again on
 * every rotation and every return from another tab, sliding the chat to the bottom for a reader who had left it where they were.
 * (The message box has its own rule for the keyboard cues, [ComposerCues].)
 */
@Composable
fun OnBump(counter: Int, act: suspend () -> Unit) {
    var seen by remember { mutableIntStateOf(counter) }
    LaunchedEffect(counter) {
        val rose = Bump.rose(seen, counter)
        seen = counter
        if (rose) act()
    }
}

object Bump {
    /** True when the count went up since it was last looked at. A count that reset or stayed is not a tap. */
    fun rose(seen: Int, now: Int): Boolean = now > seen
}
