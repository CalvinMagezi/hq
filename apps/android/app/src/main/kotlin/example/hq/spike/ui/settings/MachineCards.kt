package example.hq.spike.ui.settings

import android.content.Intent
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ui.pairing.PairingActivity
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/** One card a machine, read as one thing by a screen reader, with its access button read on its own. */
@Composable
internal fun MachineCards(cards: List<MachineCard>, busy: Boolean, onGiveAccess: (MachineCard) -> Unit, onLimitAccess: (MachineCard) -> Unit) {
    cards.forEachIndexed { i, m ->
        Group(spaced = i > 0) {
            Column(
                Modifier.fillMaxWidth().semantics(mergeDescendants = true) {}.padding(horizontal = 16.dp, vertical = 12.dp),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(m.name, style = HqType.BodyBold, color = Mts.Ink)
                m.tag?.let { Text(it, style = HqType.BodySm, color = Mts.InkMuted) }
                Text(m.status, style = HqType.BodySm, color = if (m.on) Mts.BrandGreen else Mts.Amber)
                m.details.forEach { Text(it, style = HqType.BodySm, color = Mts.InkMuted) }
                m.warnings.forEach { Text(it, style = HqType.BodySm, color = Mts.Amber) }
                m.fullAccess?.let { full ->
                    Text(stringResource(if (full) R.string.machine_access_full else R.string.machine_access_limited), style = HqType.BodySm, color = if (full) Mts.Ink else Mts.InkMuted)
                }
            }
            m.fullAccess?.let { full ->
                Box(
                    Modifier.fillMaxWidth().heightIn(min = 48.dp)
                        .clickable(enabled = !busy, role = Role.Button) { if (full) onLimitAccess(m) else onGiveAccess(m) }
                        .padding(horizontal = 16.dp, vertical = 12.dp),
                ) {
                    Text(stringResource(if (full) R.string.machine_access_limit else R.string.machine_access_give), style = HqType.BodyBold, color = Mts.BrandBlue)
                }
            }
        }
    }
}

/** Opens the paired devices page, where a computer is added or removed. */
@Composable
internal fun ManageMachinesRow() {
    val context = LocalContext.current
    Group(spaced = true) {
        Box(
            Modifier.fillMaxWidth().heightIn(min = 56.dp)
                .clickable(role = Role.Button) { context.startActivity(Intent(context, PairingActivity::class.java)) }
                .padding(horizontal = 16.dp, vertical = 16.dp),
        ) {
            Text(stringResource(R.string.machine_manage), style = HqType.BodyBold, color = Mts.BrandBlue)
        }
    }
}
