package example.hq.spike.ui.chat

import android.content.Context
import androidx.test.core.app.ApplicationProvider
import example.hq.spike.voice.Ears
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class ComposerDictationTest {
    private val app: Context = ApplicationProvider.getApplicationContext()
    private val scope = CoroutineScope(Dispatchers.Unconfined)
    private val state = MutableStateFlow(ChatUiState())
    private val kept = mutableListOf<String>()
    private var onCall = false

    @After fun close() = scope.cancel()

    private fun dictation(hear: Hear) = ComposerDictation(app, state, scope, { kept += it }, hear) { onCall }

    private fun say(id: Int) = app.getString(id)

    @Test fun wordsAppearAsTheyAreSaidAndEachPartialReplacesTheLast() {
        state.update { it.copy(draft = "Check the backup") }
        val seen = mutableListOf<String>()
        dictation { _, rec, part ->
            rec()
            part("and"); seen += state.value.draft
            part("and the logs"); seen += state.value.draft
            "and the logs"
        }.start(16, 16)
        assertEquals(listOf("Check the backup and", "Check the backup and the logs"), seen)
        assertEquals("Check the backup and the logs", state.value.draft)
        assertEquals(listOf("Check the backup and the logs"), kept)
        assertEquals(DictationPhase.Off, state.value.dictation.phase)
        assertEquals(29, state.value.dictation.cursor)
    }

    @Test fun wordsGoInAtTheCursorAndTheRestStaysWhereItWas() {
        state.update { it.copy(draft = "Meet at noon") }
        dictation { _, rec, part -> rec(); part("tomorrow"); "tomorrow" }.start(4, 4)
        assertEquals("Meet tomorrow at noon", state.value.draft)
        assertEquals(13, state.value.dictation.cursor)
    }

    @Test fun aSelectedStretchIsReplacedAndNothingElse() {
        state.update { it.copy(draft = "Hello cruel world") }
        dictation { _, rec, part -> rec(); part("kind"); "kind" }.start(6, 11)
        assertEquals("Hello kind world", state.value.draft)
    }

    @Test fun attachmentsAndTheDraftAroundTheWordsAreKept() {
        val note = ContextRef(ContextRef.Kind.Note, "a/b.md", "B")
        state.update { it.copy(draft = "see", contexts = listOf(note), replyingTo = "m1", offRecord = true) }
        dictation { _, rec, part -> rec(); part("this"); "this" }.start(3, 3)
        assertEquals("see this", state.value.draft)
        assertEquals(listOf(note), state.value.contexts)
        assertEquals("m1", state.value.replyingTo)
        assertTrue(state.value.offRecord)
    }

    @Test fun theBoxShowsListeningFromTheStartAndOffAtTheEnd() {
        var during: DictationPhase? = null
        var before: DictationPhase? = null
        dictation { _, rec, part ->
            before = state.value.dictation.phase
            rec()
            during = state.value.dictation.phase
            part("hi")
            "hi"
        }.start(0, 0)
        assertEquals(DictationPhase.Starting, before)
        assertEquals(DictationPhase.Listening, during)
        assertEquals(DictationPhase.Off, state.value.dictation.phase)
    }

    @Test fun nothingHeardLeavesTheBoxAsItWasAndSaysSoOnlyWhenItGaveUp() {
        state.update { it.copy(draft = "keep me") }
        dictation { _, rec, _ -> rec(); "" }.start(7, 7)
        assertEquals("keep me", state.value.draft)
        assertEquals(say(example.hq.spike.R.string.chat_voice_nothing), state.value.notice?.text)
        assertTrue(kept.isEmpty())
        state.update { it.copy(notice = null) }
        dictation { stop, rec, _ -> rec(); stop.set(true); "" }.start(7, 7)
        assertEquals("keep me", state.value.draft)
        assertNull("Stop pressed at once is not an error", state.value.notice)
    }

    @Test fun aBusyMicrophoneSaysSoAndChangesNothing() {
        state.update { it.copy(draft = "keep me") }
        dictation { _, _, _ -> throw Ears.Busy() }.start(7, 7)
        assertEquals("keep me", state.value.draft)
        assertEquals(say(example.hq.spike.R.string.chat_voice_busy), state.value.notice?.text)
        assertEquals(DictationPhase.Off, state.value.dictation.phase)
    }

    @Test fun aFailureSaysSoAndKeepsTheWordsHeardSoFar() {
        state.update { it.copy(draft = "a") }
        dictation { _, rec, part -> rec(); part("b"); error("engine") }.start(1, 1)
        assertEquals("a b", state.value.draft)
        assertEquals(say(example.hq.spike.R.string.chat_voice_failed), state.value.notice?.text)
        assertEquals(listOf("a b"), kept)
        assertEquals(DictationPhase.Off, state.value.dictation.phase)
    }

    @Test fun onACallItNeverStarts() {
        onCall = true
        var heard = false
        dictation { _, _, _ -> heard = true; "x" }.start(0, 0)
        assertFalse(heard)
        assertEquals(say(example.hq.spike.R.string.chat_voice_on_call), state.value.notice?.text)
        assertEquals(DictationPhase.Off, state.value.dictation.phase)
    }

    @Test fun whenTheBoxChangesUnderIt_itLetsGoInsteadOfWritingOverIt() {
        state.update { it.copy(draft = "one", threadId = "t1") }
        var flag: AtomicBoolean? = null
        dictation { stop, rec, part ->
            flag = stop
            rec()
            part("two")
            // A pill, a quick reply or another chat puts other words in the box.
            state.update { it.copy(draft = "other") }
            part("two three")
            "two three"
        }.start(3, 3)
        assertEquals("other", state.value.draft)
        assertTrue(flag!!.get())
        assertEquals(DictationPhase.Off, state.value.dictation.phase)
    }

    @Test fun stopEndsTheRequestAndTheLastWordsStay() {
        state.update { it.copy(draft = "") }
        lateinit var d: ComposerDictation
        d = dictation { stop, rec, part ->
            rec()
            part("remind me")
            d.stop()
            assertTrue(stop.get())
            "remind me to call"
        }
        d.start(0, 0)
        assertEquals("Remind me to call", state.value.draft)
    }

    @Test fun aSecondStartWhileListeningDoesNothing() {
        var starts = 0
        val gate = kotlinx.coroutines.CompletableDeferred<Unit>()
        val d = dictation { _, rec, _ -> starts++; rec(); gate.await(); "x" }
        d.start(0, 0)
        d.start(0, 0)
        assertEquals(1, starts)
        gate.complete(Unit)
    }
}
