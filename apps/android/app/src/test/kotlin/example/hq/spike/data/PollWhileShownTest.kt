package example.hq.spike.data

import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** The list pollers run only while the screen is in front, and read at once when it comes back. */
class PollWhileShownTest {
    private suspend fun waitFor(what: String, ok: () -> Boolean) {
        repeat(300) { if (ok()) return; delay(10) }
        throw AssertionError("did not happen in 3 s: $what")
    }

    @Test fun nothingRunsWhileTheScreenIsAway() = runBlocking {
        val shown = MutableStateFlow(false)
        val steps = AtomicInteger()
        val job = launch(Dispatchers.Default, CoroutineStart.DEFAULT) { pollWhileShown(20, shown) { steps.incrementAndGet() } }
        delay(150)
        assertEquals(0, steps.get())
        job.cancel()
    }

    @Test fun itStepsAtOnceWhenTheScreenComesAndKeepsGoingWhileItStays() = runBlocking {
        val shown = MutableStateFlow(false)
        val steps = AtomicInteger()
        val job = launch(Dispatchers.Default) { pollWhileShown(20, shown) { steps.incrementAndGet() } }
        shown.value = true
        waitFor("a first step") { steps.get() >= 1 }
        waitFor("a second step from the beat") { steps.get() >= 3 }
        job.cancel()
    }

    @Test fun itStopsWhenTheScreenGoesAwayAndStepsAgainAtOnceOnReturn() = runBlocking {
        val shown = MutableStateFlow(true)
        val steps = AtomicInteger()
        val job = launch(Dispatchers.Default) { pollWhileShown(10_000, shown) { steps.incrementAndGet() } }
        waitFor("the first step") { steps.get() == 1 }
        shown.value = false
        delay(100)
        shown.value = true
        // The beat is ten seconds, so a second step in this time is the one made on return.
        waitFor("a step on return") { steps.get() == 2 }
        shown.value = false
        delay(100)
        assertTrue(steps.get() == 2)
        job.cancel()
    }

    @Test fun aHeldBackListStepsAtOnceTheFirstTimeAndWaitsOnReturn() = runBlocking {
        val shown = MutableStateFlow(false)
        val steps = AtomicInteger()
        val job = launch(Dispatchers.Default) { pollWhileShown(10_000, shown, onReturnAfterMs = 500) { steps.incrementAndGet() } }
        shown.value = true
        waitFor("the first step, not held back") { steps.get() == 1 }
        shown.value = false
        delay(100)
        shown.value = true
        delay(150)
        assertEquals("still held back", 1, steps.get())
        waitFor("the step after the wait") { steps.get() == 2 }
        job.cancel()
    }

    @Test fun aBurstOfCountsIsOneReadAndACountDuringAReadGetsOneMore() = runBlocking {
        val moved = MutableStateFlow(0)
        val shown = MutableStateFlow(true)
        val reads = AtomicInteger()
        val job = launch(Dispatchers.Default) { readWhenMoved(moved, shown, settleMs = 100) { reads.incrementAndGet(); delay(200) } }
        delay(50)
        assertEquals("nothing moved yet", 0, reads.get())
        moved.value = 1
        moved.value = 2
        waitFor("one read for the burst") { reads.get() == 1 }
        moved.value = 3
        waitFor("one more for the count that arrived during it") { reads.get() == 2 }
        delay(400)
        assertEquals(2, reads.get())
        job.cancel()
    }

    @Test fun aCountMissedWhileAwayIsReadOnTheWayBack() = runBlocking {
        val moved = MutableStateFlow(0)
        val shown = MutableStateFlow(false)
        val reads = AtomicInteger()
        val job = launch(Dispatchers.Default) { readWhenMoved(moved, shown, settleMs = 10) { reads.incrementAndGet() } }
        delay(50)
        moved.value = 1
        delay(100)
        assertEquals(0, reads.get())
        shown.value = true
        waitFor("the read on return") { reads.get() == 1 }
        job.cancel()
    }

    @Test fun theAwayBeatIsSlowerThanTheFrontBeat() {
        assertEquals(1_000L, beatMs(1_000, 5_000, onScreen = true))
        assertEquals(5_000L, beatMs(1_000, 5_000, onScreen = false))
    }
}
