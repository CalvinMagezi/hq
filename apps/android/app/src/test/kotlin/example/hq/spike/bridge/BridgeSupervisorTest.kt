package example.hq.spike.bridge

import android.app.Application
import java.io.InputStream
import java.io.InterruptedIOException
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit.SECONDS
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowLog

private const val WAIT_SECONDS = 5L

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [33], application = Application::class)
class BridgeSupervisorTest {
    @Test
    fun closingThePipeDuringReadEndsTheLoop() {
        val reading = CountDownLatch(1)
        val closed = CountDownLatch(1)
        val pipe = object : InputStream() {
            override fun read(): Int {
                reading.countDown()
                check(closed.await(WAIT_SECONDS, SECONDS))
                // The desktop JVM does not report Android's interrupted pipe read.
                throw InterruptedIOException("read interrupted by close() on another thread")
            }

            override fun close() = closed.countDown()
        }
        val executor = Executors.newSingleThreadExecutor()
        try {
            val run = executor.submit {
                BridgeSupervisor.readBridgeLines(pipe, { true }) { error("Unexpected bridge line") }
            }
            assertTrue(reading.await(WAIT_SECONDS, SECONDS))
            pipe.close()
            run.get(WAIT_SECONDS, SECONDS)
            assertEquals("InterruptedIOException", ShadowLog.getLogsForTag("HQBRIDGE").single().msg)
        } finally {
            executor.shutdownNow()
        }
    }

    @Test fun aBridgeThatKeepsEndingIsStartedLessAndLessOften() {
        assertEquals(4_000L, BridgeSupervisor.nextBackoff(ranMs = 500, last = 2_000))
        assertEquals(60_000L, BridgeSupervisor.nextBackoff(ranMs = 500, last = 45_000))
        assertEquals(2_000L, BridgeSupervisor.nextBackoff(ranMs = 60_000, last = 60_000))
    }
}
