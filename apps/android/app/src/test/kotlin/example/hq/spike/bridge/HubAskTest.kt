package example.hq.spike.bridge

import android.os.FileObserver
import androidx.test.core.app.ApplicationProvider
import example.hq.spike.Bell
import java.io.File
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class HubAskTest {
    @Test fun onlyTheFileThatAsksRings() {
        val bell = Bell()
        val ask = HubAsk(File("/tmp"), "device-facts.want", bell)
        ask.onEvent(FileObserver.CLOSE_WRITE, "hq.log")
        ask.onEvent(FileObserver.CLOSE_WRITE, null)
        assertFalse(bell.await(1))
        ask.onEvent(FileObserver.CLOSE_WRITE, "device-facts.want")
        assertTrue(bell.await(1))
    }

    /** The loops wait up to a minute now, so the end of the service has to end them, or an old one would run beside the new one. */
    @Test fun aLoopWritesItsReportAndEndsAsSoonAsTheServiceDoes() {
        val c = ApplicationProvider.getApplicationContext<android.app.Application>()
        val report = File(File(c.filesDir, "hqhome"), DeviceFactsRules.FILE)
        val alive = AtomicBoolean(true)
        val loops = listOf(thread { DeviceFactsWatch.watch(c) { alive.get() } }, thread { DeviceAppsWatch.watch(c) { alive.get() } })
        val end = System.nanoTime() + 10_000_000_000L
        while (!report.exists() && System.nanoTime() < end) Thread.sleep(20)
        assertTrue("the first report is written at once", report.exists())
        alive.set(false)
        DeviceFactsWatch.wake()
        DeviceAppsWatch.wake()
        loops.forEach { it.join(5_000); assertFalse(it.isAlive) }
    }
}
