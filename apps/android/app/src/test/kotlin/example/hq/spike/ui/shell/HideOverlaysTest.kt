package example.hq.spike.ui.shell

import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.ComponentActivity
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.io.File

/** Other apps' floating windows stay hidden for as long as anything that must not be covered is on the screen. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class HideOverlaysTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test fun twoCardsShareOneHoldAndTheLastOneEndsIt() {
        var first by mutableStateOf(true)
        var second by mutableStateOf(true)
        rule.setContent {
            if (first) HideOverlays()
            if (second) HideOverlays()
        }
        rule.waitForIdle()
        val window = rule.activity.window
        assertTrue(OverlayGuard.held(window))
        first = false
        rule.waitForIdle()
        assertTrue(OverlayGuard.held(window))
        second = false
        rule.waitForIdle()
        assertFalse(OverlayGuard.held(window))
    }

    @Test fun theAppMayHideThemAndThePlacesThatMustNotBeCoveredAsk() {
        val app = rule.activity.packageManager.getPackageInfo(rule.activity.packageName, PackageManager.GET_PERMISSIONS)
        assertTrue(Manifest.permission.HIDE_OVERLAY_WINDOWS in app.requestedPermissions.orEmpty())
        for (file in listOf("ui/lock/LockScreen.kt", "ui/inbox/InboxScreen.kt", "ui/pairing/PairingScreen.kt")) {
            assertTrue(file, "    HideOverlays()\n" in File("src/main/kotlin/example/hq/spike/$file").readText())
        }
    }
}
