package online.agenthq.keys

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.os.PersistableBundle
import java.io.File
import java.time.Duration
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowSystemClock
import org.robolectric.util.ReflectionHelpers

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class ClipboardKeeperTest {
    private val context: Context = RuntimeEnvironment.getApplication()
    private val manager = context.getSystemService(ClipboardManager::class.java)
    private var passwordField = false
    private fun keeper() = ClipboardKeeper(context, { passwordField }, {})

    private fun copy(text: String, sensitive: Boolean = false) {
        val clip = ClipData.newPlainText("", text)
        if (sensitive) {
            clip.description.extras = PersistableBundle().apply { putBoolean("android.content.extra.IS_SENSITIVE", true) }
        }
        ShadowSystemClock.advanceBy(Duration.ofMillis(10))
        manager.setPrimaryClip(clip)
        // A phone stamps each copy with the wall clock; Robolectric stamps the uptime, so set it here.
        ReflectionHelpers.callInstanceMethod<Unit>(
            manager.primaryClip!!.description, "setTimestamp",
            ReflectionHelpers.ClassParameter.from(Long::class.javaPrimitiveType, System.currentTimeMillis()),
        )
    }

    @Test
    fun aCopyIsKeptAndSurvivesARestart() {
        val first = keeper()
        copy("directions to the farm")
        first.read()
        first.release()
        assertEquals(listOf("directions to the farm"), keeper().list().map { it.text })
    }

    @Test
    fun whatAnAppMarksPrivateOrWhatIsCopiedInAPasswordFieldIsNotKept() {
        val keeper = keeper()
        copy("marked private by its app", sensitive = true)
        keeper.read()
        passwordField = true
        copy("copied in a password box")
        keeper.read()
        passwordField = false
        keeper.read()
        assertEquals(emptyList<Clip>(), keeper.list())
        val file = File(context.noBackupFilesDir, "clips")
        assertEquals(1, file.readLines().size)
    }

    @Test
    fun openingAPasswordFieldDoesNotThrowAwayAnEarlierCopy() {
        passwordField = true
        val before = keeper()
        before.release()
        copy("account 0140 copied earlier")
        val keeper = keeper()
        keeper.catchUp()
        assertEquals(emptyList<Clip>(), keeper.list())
        passwordField = false
        keeper.catchUp()
        assertEquals(listOf("account 0140 copied earlier"), keeper.list().map { it.text })
    }
}
