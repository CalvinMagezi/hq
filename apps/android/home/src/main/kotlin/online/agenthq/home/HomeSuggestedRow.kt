package online.agenthq.home

import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.sp

private val SuggestedLabelSize = 12.sp

/** The apps usually opened around now, just above the dock where a thumb already is. */
@Composable
internal fun SuggestedRow(apps: List<LaunchableApp>, launch: (LaunchableApp) -> Unit) {
    Row(
        Modifier.fillMaxWidth().padding(vertical = Tokens.Gap).testTag("home-suggested"),
        horizontalArrangement = Arrangement.spacedBy(Tokens.Gap),
    ) {
        // Fixed quarters, so an icon stays under the same spot however many there are.
        apps.forEach { SuggestedApp(it, launch, Modifier.weight(1f)) }
        repeat(SUGGESTED_CAP - apps.size) { Spacer(Modifier.weight(1f)) }
    }
}

@Composable
private fun SuggestedApp(app: LaunchableApp, launch: (LaunchableApp) -> Unit, modifier: Modifier) {
    val bitmap = rememberAppIcon(app)
    Column(
        modifier.clip(RoundedCornerShape(Tokens.SmallRadius)).appActions(app) { launch(app) }
            .heightIn(min = Tokens.TouchTarget),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        if (bitmap != null) Image(bitmap, null, Modifier.size(Tokens.AppIcon).notifiedDot(app.packageName))
        BasicText(
            app.label,
            style = TextStyle(
                fontFamily = Tokens.Font, color = Tokens.Ink, fontSize = SuggestedLabelSize, textAlign = TextAlign.Center,
            ),
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}
