package example.hq.spike.voice

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class LastWordsTest {
    /** Reads sound the way the phone's model does: 1.28 s at a time, once it also has the 0.13 s after it. */
    private class Pieces(private var heard: Int) {
        private var read = 0
        val end = heard
        init { while (ready()) decode() }
        fun quiet(n: Int) { heard += n }
        fun ready() = heard - read >= PIECE + AHEAD
        fun decode() { read += PIECE }
        /** How much silence after the speech has been read. */
        val silenceRead get() = read - end
    }

    @Test fun whereverTheSpeechStopsItIsReadWithSilenceAfterIt() {
        for (tenths in 1..60) {
            val pieces = Pieces(tenths * RATE / 10)
            val fed = LastWords.letOut(pieces::quiet, pieces::ready, pieces::decode)
            assertTrue("$tenths: ${pieces.silenceRead}", pieces.silenceRead >= LastWords.ENOUGH - AHEAD - LastWords.STEP)
            assertTrue("$tenths took $fed", fed <= LastWords.ENOUGH + PIECE + LastWords.STEP)
        }
    }

    @Test fun halfASecondOfSilenceLeftMostSpeechUnread() {
        val unread = (1..60).count { tenths -> Pieces(tenths * RATE / 10).let { it.quiet(RATE / 2); while (it.ready()) it.decode(); it.silenceRead < 0 } }
        assertTrue("$unread of 60", unread > 30)
    }

    @Test fun aRecogniserThatIsNeverReadyIsNotWaitedForForever() {
        assertEquals(LastWords.MOST, LastWords.letOut(quiet = {}, ready = { false }, decode = {}))
    }

    private companion object {
        const val RATE = 16_000
        const val PIECE = RATE * 128 / 100
        const val AHEAD = RATE * 13 / 100
    }
}
