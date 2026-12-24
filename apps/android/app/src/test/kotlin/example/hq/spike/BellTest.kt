package example.hq.spike

import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class BellTest {
    @Test fun aRingEndsTheWaitAndARingBeforeItCounts() {
        val bell = Bell()
        val waiting = CountDownLatch(1)
        val woke = CountDownLatch(1)
        thread { waiting.countDown(); if (bell.await(60_000)) woke.countDown() }
        assertTrue(waiting.await(5, TimeUnit.SECONDS))
        bell.ring()
        assertTrue("rung long before the minute was over", woke.await(5, TimeUnit.SECONDS))
        bell.ring()
        assertTrue(bell.await(0))
    }

    @Test fun oneRingEndsOneWaitAndAForgottenOneEndsNone() {
        val bell = Bell()
        bell.ring()
        bell.ring()
        assertTrue(bell.await(1))
        assertFalse(bell.await(1))
        bell.ring()
        bell.clear()
        assertFalse(bell.await(1))
    }
}
