package example.hq.spike.ui.settings

import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.LoginRun
import example.hq.spike.ui.firstrun.PlainField
import example.hq.spike.ui.helpers.OutlineButton
import example.hq.spike.ui.inbox.PrimaryButton
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/** What the owner sees under a login after pressing "Sign in". [run] is null while HQ is still looking. */
internal data class LoginShown(val name: String, val run: LoginRun? = null, val error: String? = null) {
    /** One sign-in at a time: the buttons wait while another is being looked for or asked about. */
    val going: Boolean get() = error == null && (run == null || run.going)
}

/** Names and passwords for websites. HQ types them; nobody else ever has one, so there are no levels here. */
@Composable
internal fun LockboxLogins(s: SheetScope, signIn: LoginShown?) {
    val box = s.box
    var find by remember { mutableStateOf("") }
    val found = LockboxFacts.logins(box, find)
    Said(stringResource(R.string.lockbox_logins_intro))
    box.imported?.let {
        Said(stringResource(R.string.lockbox_imported, it.added.toString(), it.changed.toString(), it.same.toString(), it.leftOut.toString()), Mts.Ink)
        Said(stringResource(R.string.lockbox_import_delete), Mts.Amber)
    }
    if (box.items.count { it.login } > LockboxFacts.LOGINS_SHOWN) PlainField(stringResource(R.string.lockbox_find), find, "", true, fieldModifier = Modifier.testTag("lockbox-find")) { find = it }
    if (found.isNotEmpty()) Lines(found.take(LockboxFacts.LOGINS_SHOWN)) { i ->
        Column {
            val sites = if (i.on) stringResource(R.string.lockbox_only_on, i.sites.joinToString(", ")) else ""
            val off = if (i.on) null else stringResource(R.string.lockbox_off)
            LockboxLine(i.label, listOf(i.account, sites).filter { it.isNotEmpty() }.joinToString("\n"), warning = off, onPress = { s.onSheet(LockboxSheet.Item(i.name)) }, mark = { ToolMark(i.label, signOf(i)) }) {
                if (i.on && !box.shut && box.trouble == null) {
                    val said = stringResource(R.string.lockbox_sign_in_one, i.label)
                    OutlineButton(stringResource(R.string.lockbox_sign_in_short), Modifier.semantics { contentDescription = said }, enabled = !s.busy && signIn?.going != true) { s.actions.onSignIn(i.name, null) }
                }
            }
            if (signIn?.name == i.name) SignInCard(s, signIn)
        }
    }
    val more = found.size - LockboxFacts.LOGINS_SHOWN
    if (more > 0) Said(stringResource(R.string.lockbox_find_more, more.toString()))
    LockboxLevels.instead(box)?.let { tool ->
        val shape = RoundedCornerShape(12.dp)
        Column(Modifier.fillMaxWidth().clip(shape).border(1.dp, Mts.BrandBlue, shape).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                ToolMark(tool.label)
                Column(Modifier.weight(1f)) {
                    Text(stringResource(R.string.lockbox_instead, tool.label), style = HqType.BodyBold, color = Mts.Ink)
                    Said(stringResource(R.string.lockbox_instead_body, tool.label))
                }
            }
            OutlineButton(stringResource(R.string.lockbox_connect_one, tool.label), Modifier.fillMaxWidth(), enabled = !s.busy) { s.onSheet(LockboxSheet.Tool("", tool)) }
        }
    }
    Head(stringResource(R.string.lockbox_login_add))
    Lines(listOf(true, false)) { bring ->
        val icon = if (bring) HqIcons.Download else HqIcons.Plus
        LockboxLine(
            stringResource(if (bring) R.string.lockbox_import else R.string.lockbox_login_new), if (bring) stringResource(R.string.lockbox_import_body) else null,
            enabled = !s.busy, onPress = { if (bring) s.actions.onImport() else s.onSheet(LockboxSheet.Key(login = true)) },
            mark = { Icon(icon, null, Modifier.size(22.dp), tint = Mts.InkMuted) },
        ) { Onward() }
    }
}

/** How a sign-in in the owner's Chrome stands, under its login. The card says the same as the one in the inbox. */
@Composable
private fun SignInCard(s: SheetScope, shown: LoginShown) {
    val run = shown.run
    val close = @Composable { OutlineButton(stringResource(R.string.lockbox_sign_in_close), enabled = !s.busy, onClick = s.actions.onCloseSignIn) }
    Column(
        Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 14.dp).testTag("lockbox-sign-in").semantics { liveRegion = LiveRegionMode.Polite },
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        when {
            shown.error != null -> { Said(shown.error, Mts.Amber); close() }
            run == null -> Said(stringResource(R.string.lockbox_sign_in_looking))
            run is LoginRun.SigningIn -> Said(stringResource(R.string.lockbox_signing_in))
            run is LoginRun.Waiting -> {
                Text(run.title, style = HqType.BodyBold, color = Mts.Ink)
                Said(run.text)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlineButton(stringResource(R.string.lockbox_sign_in_no), enabled = !s.busy) { s.actions.onAnswerSignIn(run.card, false) }
                    PrimaryButton(stringResource(R.string.lockbox_sign_in_yes), enabled = !s.busy, busy = s.busy) { s.actions.onAnswerSignIn(run.card, true) }
                }
            }
            run is LoginRun.Choose -> {
                Text(stringResource(R.string.lockbox_sign_in_choose), style = HqType.BodyBold, color = Mts.Ink)
                run.choices.forEach { c -> OutlineButton(stringResource(R.string.lockbox_sign_in_browser, c.label, c.computer), Modifier.fillMaxWidth(), enabled = !s.busy) { s.actions.onSignIn(shown.name, c) } }
                close()
            }
            run is LoginRun.Ended -> { Said(run.message, if (run.done) Mts.Ink else Mts.Amber); close() }
            else -> { Said(stringResource(if (run is LoginRun.Declined) R.string.lockbox_sign_in_declined else R.string.lockbox_sign_in_expired), Mts.Amber); close() }
        }
    }
}
