package example.hq.spike.ui.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/** The line after a star: where the message went, a way to the Shelf, and Undo. Like the one-action line, it sits at the bottom and closes by itself. */
@Composable
fun StarSnackRow(text: String, shelf: String, undo: String, onShelf: () -> Unit, onUndo: () -> Unit, modifier: Modifier = Modifier) {
    Row(
        modifier.padding(8.dp).fillMaxWidth().heightIn(min = 48.dp).background(Mts.Ink, RoundedCornerShape(6.dp)).padding(start = 16.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(text, style = HqType.BodySm, color = Mts.Surface100, modifier = Modifier.weight(1f).semantics { liveRegion = LiveRegionMode.Polite })
        Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClick = onShelf).padding(horizontal = 12.dp).testTag("open-shelf"), contentAlignment = Alignment.Center) {
            Text(shelf, style = HqType.BodySmBold, color = Mts.UndoBlue)
        }
        Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClick = onUndo).padding(horizontal = 12.dp).testTag("undo"), contentAlignment = Alignment.Center) {
            Text(undo, style = HqType.BodySmBold, color = Mts.UndoBlue)
        }
    }
}
