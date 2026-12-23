package example.hq.spike.ui.shell

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/**
 * What a list says when HQ did not answer and the phone has nothing saved to show in its place: one line and a way to ask
 * again. Without it the list is blank, and a blank list reads as "nothing here". Same look as the Vault's line.
 */
@Composable
fun NotAnsweringLine(text: String, onTryAgain: () -> Unit, modifier: Modifier = Modifier, inset: androidx.compose.ui.unit.Dp = 16.dp) {
    Row(modifier.fillMaxWidth().padding(horizontal = inset, vertical = 8.dp), horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(text, style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.weight(1f))
        Box(Modifier.heightIn(min = 48.dp).clip(CircleShape).clickable(role = Role.Button, onClick = onTryAgain).padding(horizontal = 12.dp), contentAlignment = Alignment.Center) {
            Text(stringResource(R.string.notice_action_try_again), style = HqType.BodySmBold, color = Mts.BrandBlue)
        }
    }
}
