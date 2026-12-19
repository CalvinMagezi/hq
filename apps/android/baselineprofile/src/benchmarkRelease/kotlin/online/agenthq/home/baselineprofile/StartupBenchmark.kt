package online.agenthq.home.baselineprofile

import android.content.Intent
import android.os.Bundle
import android.os.ParcelFileDescriptor
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.filters.SdkSuppress
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.UiDevice
import org.junit.Test
import org.junit.runner.RunWith

private const val STARTUP_ITERATIONS = 10
private const val MIN_LAUNCH_STATE_API = 33
private const val REPORT_STATUS = 2
private val applicationIdPattern = Regex("[a-zA-Z][a-zA-Z0-9_]*(\\.[a-zA-Z][a-zA-Z0-9_]*)+")
private val totalTimePattern = Regex("^TotalTime: (\\d+)$", RegexOption.MULTILINE)

@RunWith(AndroidJUnit4::class)
@SdkSuppress(minSdkVersion = MIN_LAUNCH_STATE_API)
class StartupBenchmark {
    @Test
    fun coldStartup() {
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val device = UiDevice.getInstance(instrumentation)
        val packageName = homeApplicationId
        require(applicationIdPattern.matches(packageName)) { "Invalid Home application ID" }
        val command = "am start -S -W -a ${Intent.ACTION_MAIN} -c ${Intent.CATEGORY_HOME} " +
            "-n $packageName/$HOME_ACTIVITY"

        // ActivityManager reports the first draw without the socket used by Perfetto's metric queries.
        val times = List(STARTUP_ITERATIONS) {
            val output = instrumentation.uiAutomation.executeShellCommand(command)
            val timing = ParcelFileDescriptor.AutoCloseInputStream(output).bufferedReader().use { it.readText() }
            check(timing.lineSequence().any { it.trim() == "Status: ok" }) { "Home launch failed" }
            check(timing.lineSequence().any { it.trim() == "LaunchState: COLD" }) { "Expected a cold launch" }
            device.awaitFirstPage()
            checkNotNull(totalTimePattern.find(timing)?.groupValues?.get(1)?.toLong()) { "Startup time missing" }
        }
        instrumentation.sendStatus(REPORT_STATUS, Bundle().apply {
            putString("stream", "\nCold startup to initial display (ms)\n${times.joinToString()}\n")
        })
    }
}
