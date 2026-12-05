package example.hq.spike.ui.settings

import android.content.Intent
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ui.pairing.PairingActivity
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/** Which pairing screen a Devices card button opens: the camera, or the code this phone shows. */
internal enum class PairStart(val screen: String) { Scan("scan"), Show("show") }

/**
 * The Devices card at the top of Settings: the two things done most (scan a code, show one) and the way to the full list. Everything
 * else about devices stays on the Devices page, which "All devices and accounts" opens, so the card is a shortcut and never a dead end.
 */
@Composable
internal fun DevicesCard(onAll: () -> Unit) {
    val context = LocalContext.current
    fun start(how: PairStart) = context.startActivity(Intent(context, PairingActivity::class.java).putExtra(PairingActivity.EXTRA_SCREEN, how.screen))
    val shape = RoundedCornerShape(12.dp)
    Column(
        Modifier.padding(start = 16.dp, top = 8.dp, end = 16.dp).fillMaxWidth().clip(shape).background(Mts.Surface100).border(1.dp, Mts.Hairline, shape).padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(stringResource(R.string.devices_title), style = HqType.BodyBold, color = Mts.Ink, modifier = Modifier.semantics { heading() })
        CardButton(stringResource(R.string.settings_devices_scan), true) { start(PairStart.Scan) }
        CardButton(stringResource(R.string.settings_devices_show), false) { start(PairStart.Show) }
        CardButton(stringResource(R.string.settings_devices_all), false, onAll)
    }
}
