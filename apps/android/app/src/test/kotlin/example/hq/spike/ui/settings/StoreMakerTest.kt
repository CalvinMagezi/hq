package example.hq.spike.ui.settings

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import org.junit.Assert.assertEquals
import org.junit.Test

/** The recovery code is given once and kept nowhere, so it may leave memory only when the owner says it is written down. */
class StoreMakerTest {
    private val maker = StoreMaker(CoroutineScope(Dispatchers.Unconfined))
    private val made = StoreMaker.State.Made("attic", "AAAA-BBBB")

    @Test fun theCodeWaitsUntilItIsWrittenDown() {
        val answer = CompletableDeferred<String>()
        maker.make("attic") { answer.await() }
        assertEquals(StoreMaker.State.Making, maker.state.value)
        answer.complete("AAAA-BBBB")
        assertEquals(made, maker.state.value)
        maker.clearFailure()
        assertEquals("opening the form again must not lose it", made, maker.state.value)
        maker.make("cellar") { "CCCC-DDDD" }
        assertEquals("a second store must not replace a code nobody wrote down", made, maker.state.value)
        maker.writtenDown()
        assertEquals(StoreMaker.State.Idle, maker.state.value)
    }

    @Test fun aSecondTapWhileItIsBeingMadeAsksOnce() {
        var asked = 0
        val answer = CompletableDeferred<String>()
        repeat(2) { maker.make("attic") { asked++; answer.await() } }
        assertEquals(1, asked)
    }

    @Test fun aFailureIsSaidAndCanBeTriedAgain() {
        maker.make("attic") { error("no answer") }
        assertEquals(StoreMaker.State.Failed, maker.state.value)
        maker.make("attic") { "AAAA-BBBB" }
        assertEquals(made, maker.state.value)
    }
}
