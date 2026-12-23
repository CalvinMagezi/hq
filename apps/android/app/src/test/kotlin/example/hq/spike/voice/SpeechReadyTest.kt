package example.hq.spike.voice

import android.content.ComponentCallbacks2
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SpeechReadyTest {
    private var keep = true
    private var front = true
    private var loaded = false
    private var busy = false
    private var short = false
    private var clock = 0L
    private var loads = 0
    private var letGo = 0
    private val waiting = mutableListOf<Pair<Long, () -> Unit>>()

    private val ready = SpeechReady(
        keepOn = { keep }, modelOnPhone = { true }, inFront = { front }, loaded = { loaded },
        load = { loads++; loaded = true },
        unload = { if (!busy) loaded = false; !busy },
        phoneShort = { short }, letGoForMemory = { letGo++ },
        later = { delayMs, work ->
            val job = delayMs to work
            waiting += job
            val callOff: () -> Unit = { waiting.remove(job) }
            callOff
        },
        now = { clock },
    )

    /** Runs what is due within [ms], as the speech thread would. */
    private fun pass(ms: Long = 0) {
        clock += ms
        waiting.filter { it.first <= ms }.forEach { waiting.remove(it); it.second() }
    }

    @Test fun theModelIsLoadedBeforeTheTapAndOnlyOnce() {
        ready.want()
        pass()
        ready.want()
        pass()
        assertTrue(loaded)
        assertEquals(1, loads)
    }

    @Test fun withTheSwitchOffNothingIsLoadedAheadAndTheModelGoesWithTheScreen() {
        keep = false
        ready.want()
        pass()
        assertEquals(0, loads)
        loaded = true
        front = false
        ready.left()
        pass()
        assertFalse(loaded)
    }

    @Test fun fiveMinutesAfterLeavingItIsLetGoUnlessTheOwnerComesBack() {
        ready.want()
        pass()
        front = false
        ready.left()
        pass(SpeechReady.KEEP_AFTER_MS - 1)
        assertTrue(loaded)
        front = true
        ready.want()
        pass(SpeechReady.KEEP_AFTER_MS)
        assertTrue(loaded)
        front = false
        ready.left()
        pass(SpeechReady.KEEP_AFTER_MS)
        assertFalse(loaded)
        assertEquals(0, letGo)
    }

    @Test fun aSheetClosingOverTheChatIsNotLeaving() {
        ready.want()
        pass()
        ready.left()
        assertTrue(waiting.isEmpty())
    }

    @Test fun aShortPhoneGetsTheMemoryBackAndIsLeftAloneForAWhile() {
        ready.want()
        pass()
        ready.memoryLow()
        pass()
        assertFalse(loaded)
        assertEquals(1, letGo)
        ready.want()
        pass()
        assertEquals(1, loads)
        clock += SpeechReady.QUIET_AFTER_SHORT_MS
        ready.want()
        pass()
        assertEquals(2, loads)
    }

    @Test fun whileSomeoneListensItIsKeptAndAskedForAgainLater() {
        ready.want()
        pass()
        front = false
        busy = true
        ready.left()
        pass(SpeechReady.KEEP_AFTER_MS)
        assertTrue(loaded)
        busy = false
        pass(SpeechReady.RETRY_MS)
        assertFalse(loaded)
    }

    @Test fun nothingIsLoadedIntoAPhoneThatIsShortNow() {
        short = true
        ready.want()
        pass()
        assertEquals(0, loads)
    }

    @Test fun onlyRealShortageCounts() {
        assertTrue(VoiceEngines.memoryShort(ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW))
        assertTrue(VoiceEngines.memoryShort(ComponentCallbacks2.TRIM_MEMORY_BACKGROUND))
        assertFalse(VoiceEngines.memoryShort(ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN))
    }
}
