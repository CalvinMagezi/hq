package example.hq.spike.ui.work

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.WorkItem
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.shell.Words
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/** Inside a running job: what it is doing now, the steps behind it, and where the answer will land. */
@Composable
fun JobNow(item: WorkItem, modifier: Modifier = Modifier) {
    val context = LocalContext.current
    val w = remember(context) { Words.of(context) }
    val shape = RoundedCornerShape(18.dp)
    Column(modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Column(
            Modifier.fillMaxWidth().clip(shape).background(Mts.Surface100).border(1.dp, Mts.Line, shape).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(stringResource(R.string.work_now), style = HqType.Caption, color = Mts.InkMuted)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                CircularProgressIndicator(Modifier.size(14.dp), color = Mts.BrandGreen, strokeWidth = 2.dp)
                Text(WorkWords.heading(w, item), style = HqType.BodyBold, color = Mts.Ink)
            }
            item.steps.filter { it.done }.mapNotNull { WorkWords.done(w, it.words) }.forEach { line ->
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    Icon(HqIcons.Check, null, Modifier.size(14.dp), tint = Mts.BrandGreen)
                    Text(line, style = HqType.BodySm, color = Mts.InkMuted)
                }
            }
        }
        Text(stringResource(R.string.work_answer_comes), Modifier.fillMaxWidth(), style = HqType.Caption, color = Mts.InkMuted, textAlign = TextAlign.Center)
    }
}
