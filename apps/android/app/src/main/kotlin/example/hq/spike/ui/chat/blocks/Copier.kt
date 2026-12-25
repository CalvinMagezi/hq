package example.hq.spike.ui.chat.blocks

import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.LocalClipboard
import example.hq.spike.data.Clip
import kotlinx.coroutines.launch

/** Puts plain text on the clipboard, marked sensitive when it holds a key or a password. */
@Composable
fun rememberCopier(): (String) -> Unit {
    val clipboard = LocalClipboard.current
    val scope = rememberCoroutineScope()
    return remember(clipboard) { { text -> scope.launch { clipboard.setClipEntry(ClipEntry(Clip.of("HQ", text))) }; Unit } }
}
