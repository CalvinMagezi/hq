package example.hq.spike.ui.settings

import android.content.Intent
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ui.pairing.PairingActivity
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/** Which pairing screen a row opens: the camera, or the code this phone shows. */
internal enum class PairStart(val screen: String) { Scan("scan"), Show("show") }

/**
 * The two things done most on the Devices page: scan a code, show one. They used to be a card on Home; Home now has one plain Other devices
 * row that opens this page, so the buttons sit at the top of it, above the list of devices and accounts.
 */
@Composable
internal fun PairRows() {
    val context = LocalContext.current
    fun start(how: PairStart) = context.startActivity(Intent(context, PairingActivity::class.java).putExtra(PairingActivity.EXTRA_SCREEN, how.screen))
    Group {
        listOf(R.string.settings_devices_scan to PairStart.Scan, R.string.settings_devices_show to PairStart.Show).forEachIndexed { i, (label, how) ->
            if (i > 0) Divider()
            Row(
                Modifier.fillMaxWidth().heightIn(min = 56.dp).clickable(role = Role.Button) { start(how) }.padding(horizontal = 16.dp, vertical = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(stringResource(label), style = HqType.BodyBold, color = Mts.BrandBlue)
            }
        }
    }
}
