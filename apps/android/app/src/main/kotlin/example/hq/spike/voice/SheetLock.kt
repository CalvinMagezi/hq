package example.hq.spike.voice

import android.app.KeyguardManager
import android.content.Intent
import androidx.activity.ComponentActivity
import androidx.compose.runtime.mutableStateOf
import example.hq.spike.data.AppLock
import example.hq.spike.measure.Counter
import example.hq.spike.measure.Counters

/** HQ's notes and tasks are never shown or heard over the lock screen: a sheet that opens over other apps has the owner unlock first. */
class SheetLock(private val sheet: ComponentActivity) {
    /** The sheet may show what it has. */
    val open = mutableStateOf(false)
    /** The unlock prompt is up; the sheet stays while it is, since the prompt itself hides the sheet. */
    var asking = false
        private set

    fun openThen(then: () -> Unit) {
        val keyguard = sheet.getSystemService(KeyguardManager::class.java)
        if (!keyguard.isKeyguardLocked) return pin(then)
        open.value = false
        asking = true
        keyguard.requestDismissKeyguard(sheet, object : KeyguardManager.KeyguardDismissCallback() {
            override fun onDismissSucceeded() {
                asking = false
                Counters.get(sheet).bump(Counter.LockedUnlocked)
                pin(then)
            }

            override fun onDismissCancelled() = gaveUp()

            override fun onDismissError() = gaveUp()
        })
    }

    private fun pin(then: () -> Unit) {
        if (!appLockAllows()) return toLock()
        open.value = true
        then()
    }

    /** The sheet shows HQ's replies, so with a PIN set it opens only under a live unlock, like every other screen of the app. */
    private fun appLockAllows(): Boolean =
        AppLock.mayOpenSheet(AppLock.wasSet(sheet), AppLock.token != null, AppLock.leftAt, System.currentTimeMillis(), AppLock.awayMinutes)

    /** The PIN is asked for in the app: the sheet steps aside and the shell shows the lock. The microphone was never opened. */
    private fun toLock() {
        sheet.startActivity(Intent(sheet, example.hq.spike.ShellActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP))
        sheet.finish()
    }

    private fun gaveUp() {
        Counters.get(sheet).bump(Counter.LockedCancelled)
        asking = false
        sheet.finish()
    }
}
