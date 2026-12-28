package example.hq.spike.update

import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** An install of the keyboard, launcher or HQ engine never ends in a state the owner cannot get out of. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class SecondaryInstallStateTest {
    private val c: Context get() = ApplicationProvider.getApplicationContext()
    private val engine = SecondaryUpdater.forPackage(SecondaryPackage.Engine)
    private val prefs get() = c.getSharedPreferences("update", Context.MODE_PRIVATE)
    private val entry = SecondaryEntry(999_999, "https://example.com/engine.apk", "a".repeat(64), 26, 40_000_000, minApp = 1)

    @Before fun offered() {
        UpdateLogic.repo = "example/hq"
        shadowOf(c.packageManager).setCanRequestPackageInstalls(true)
        engine.request = { _, _, _ -> }
        engine.clearOffer()
        engine.onResult(c, PackageInstaller.STATUS_FAILURE_ABORTED, null, null)
        engine.consider(c, ChannelManifest("1.0", 1, "https://example.com/app.apk", "a".repeat(64), 26, secondary = mapOf(SecondaryPackage.Engine to entry)), 35, 0, true)
        assertEquals(SecondaryState.Offered(entry), engine.state.value)
    }

    private fun working() = engine.state.value.also { assertTrue(it.toString(), it is SecondaryState.Working) } as SecondaryState.Working

    /** What [SecondaryUpdater] saves when it hands a session to Android. */
    private fun committed(at: Long = System.currentTimeMillis()) = prefs.edit().putInt("engine_session", 41).putLong("engine_install_at", at).apply()

    private fun manifestWith(e: SecondaryEntry) = ChannelManifest("1.0", 1, "https://example.com/app.apk", "a".repeat(64), 26, secondary = mapOf(SecondaryPackage.Engine to e))

    @Test fun aDownloadThatIsNotRunningMakesWayForANewerBuild() {
        engine.install(c)
        working()
        val newer = entry.copy(versionCode = entry.versionCode + 1)
        engine.consider(c, manifestWith(newer), 35, 0, true)
        assertEquals(SecondaryState.Offered(newer), engine.state.value)
    }

    @Test fun anInstallOnItsWayIsNotReplacedByANewerBuild() {
        engine.install(c)
        committed()
        engine.onResult(c, PackageInstaller.STATUS_PENDING_USER_ACTION, Intent("confirm"), null)
        engine.consider(c, manifestWith(entry.copy(versionCode = entry.versionCode + 1)), 35, 0, true)
        assertEquals(entry, working().entry)
    }

    @Test fun aRefusalKeepsAndroidsReason() {
        engine.install(c)
        committed()
        engine.onResult(c, PackageInstaller.STATUS_FAILURE_STORAGE, null, "INSTALL_FAILED_INSUFFICIENT_STORAGE: no room")
        assertEquals(SecondaryState.Failed(ProblemKind.NotInstalled, entry, "INSTALL_FAILED_INSUFFICIENT_STORAGE"), engine.state.value)
        assertTrue(!prefs.contains("engine_session"))
    }

    @Test fun anInstallAndroidNeverAnswersEnds() {
        engine.install(c)
        committed()
        engine.recover(c)
        assertTrue(engine.state.value.toString(), engine.state.value is SecondaryState.Working)
        committed(at = System.currentTimeMillis() - UpdateLogic.INSTALL_QUIET_MS - 1)
        engine.recover(c)
        assertEquals(SecondaryState.Failed(ProblemKind.NoAnswer, entry), engine.state.value)
        assertTrue(!prefs.contains("engine_session"))
    }

    @Test fun aConfirmNobodyTapsGoesBackToTheOffer() {
        engine.install(c)
        committed()
        engine.onResult(c, PackageInstaller.STATUS_PENDING_USER_ACTION, Intent("confirm"), null)
        prefs.edit().putLong("engine_install_at", System.currentTimeMillis() - UpdateLogic.CONFIRM_WAIT_MS - 1).apply()
        engine.recover(c)
        assertEquals(SecondaryState.Offered(entry), engine.state.value)
    }

    @Test fun confirmInstallStartsAFreshInstall() {
        engine.install(c)
        committed()
        engine.onResult(c, PackageInstaller.STATUS_PENDING_USER_ACTION, Intent("confirm"), null)
        engine.install(c)
        assertNull(working().confirm)
        assertTrue(!prefs.contains("engine_session"))
    }

    @Test fun aSessionLeftByAnEarlierRunDoesNotSwallowTheTap() {
        val installer = c.packageManager.packageInstaller
        val old = installer.createSession(PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL))
        prefs.edit().putInt("engine_session", old).putLong("engine_install_at", 1).apply()
        engine.install(c)
        assertTrue(engine.state.value.toString(), engine.state.value is SecondaryState.Working)
        assertNull(installer.getSessionInfo(old))
    }
}
