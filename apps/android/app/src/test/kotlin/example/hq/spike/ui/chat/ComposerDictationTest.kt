package example.hq.spike.ui.chat

import android.content.Context
import androidx.test.core.app.ApplicationProvider
import example.hq.spike.measure.Counter
import example.hq.spike.voice.Ears
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.CompletableDeferred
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
    private var clock = 0L
    private val counted = mutableListOf<Pair<Counter, Int>>()
    private val lookedOver = mutableListOf<String>()

    @After fun close() = scope.cancel()

    private fun dictation(hear: Hear) = ComposerDictation(app, state, scope, { kept += it }, hear, onCall = { onCall }, now = { clock }, count = { c, slot -> counted += c to slot }, heard = { text, from, to -> lookedOver += text.substring(from, to).trim() })

    private fun say(id: Int) = app.getString(id)

    @Test fun wordsAppearAsTheyAreSaidAndEachPartialReplacesTheLast() {
        state.update { it.copy(draft = "Check the backup") }
        val seen = mutableListOf<String>()
        dictation { _, rec, part, _ ->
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
        dictation { _, rec, part, _ -> rec(); part("tomorrow"); "tomorrow" }.start(4, 4)
        assertEquals("Meet tomorrow at noon", state.value.draft)
        assertEquals(13, state.value.dictation.cursor)
    }

    @Test fun aSelectedStretchIsReplacedAndNothingElse() {
        state.update { it.copy(draft = "Hello cruel world") }
        dictation { _, rec, part, _ -> rec(); part("kind"); "kind" }.start(6, 11)
        assertEquals("Hello kind world", state.value.draft)
    }

    @Test fun attachmentsAndTheDraftAroundTheWordsAreKept() {
        val note = ContextRef(ContextRef.Kind.Note, "a/b.md", "B")
        state.update { it.copy(draft = "see", contexts = listOf(note), replyingTo = "m1", offRecord = true) }
        dictation { _, rec, part, _ -> rec(); part("this"); "this" }.start(3, 3)
        assertEquals("see this", state.value.draft)
        assertEquals(listOf(note), state.value.contexts)
        assertEquals("m1", state.value.replyingTo)
        assertTrue(state.value.offRecord)
    }

    @Test fun theBoxShowsListeningFromTheStartAndOffAtTheEnd() {
        var during: DictationPhase? = null
        var before: DictationPhase? = null
        dictation { _, rec, part, _ ->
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
        dictation { _, rec, _, _ -> rec(); "" }.start(7, 7)
        assertEquals("keep me", state.value.draft)
        assertEquals(say(example.hq.spike.R.string.chat_voice_nothing), state.value.notice?.text)
        assertTrue(kept.isEmpty())
        state.update { it.copy(notice = null) }
        dictation { stop, rec, _, _ -> rec(); stop.set(true); "" }.start(7, 7)
        assertEquals("keep me", state.value.draft)
        assertNull("Stop pressed at once is not an error", state.value.notice)
    }

    @Test fun aBusyMicrophoneSaysSoAndChangesNothing() {
        state.update { it.copy(draft = "keep me") }
        dictation { _, _, _, _ -> throw Ears.Busy() }.start(7, 7)
        assertEquals("keep me", state.value.draft)
        assertEquals(say(example.hq.spike.R.string.chat_voice_busy), state.value.notice?.text)
        assertEquals(DictationPhase.Off, state.value.dictation.phase)
    }

    @Test fun aFailureSaysSoAndKeepsTheWordsHeardSoFar() {
        state.update { it.copy(draft = "a") }
        dictation { _, rec, part, _ -> rec(); part("b"); error("engine") }.start(1, 1)
        assertEquals("a b", state.value.draft)
        assertEquals(say(example.hq.spike.R.string.chat_voice_failed), state.value.notice?.text)
        assertEquals(listOf("a b"), kept)
        assertEquals(DictationPhase.Off, state.value.dictation.phase)
    }

    @Test fun onACallItNeverStarts() {
        onCall = true
        var heard = false
        dictation { _, _, _, _ -> heard = true; "x" }.start(0, 0)
        assertFalse(heard)
        assertEquals(say(example.hq.spike.R.string.chat_voice_on_call), state.value.notice?.text)
        assertEquals(DictationPhase.Off, state.value.dictation.phase)
    }

    @Test fun whenTheBoxChangesUnderIt_itLetsGoInsteadOfWritingOverIt() {
        state.update { it.copy(draft = "one", threadId = "t1") }
        var flag: AtomicBoolean? = null
        dictation { stop, rec, part, _ ->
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
        d = dictation { stop, rec, part, _ ->
            rec()
            part("remind me")
            d.stop()
            assertTrue(stop.get())
            "remind me to call"
        }
        d.start(0, 0)
        assertEquals("Remind me to call", state.value.draft)
    }

    @Test fun theOwnerIsToldToTalkOnlyOnceTheMicrophoneRecords() {
        val open = CompletableDeferred<Unit>()
        val end = CompletableDeferred<Unit>()
        dictation { _, rec, _, _ -> open.await(); rec(); end.await(); "" }.start(0, 0)
        assertEquals(DictationPhase.Starting, state.value.dictation.phase)
        open.complete(Unit)
        assertEquals(DictationPhase.Listening, state.value.dictation.phase)
        end.complete(Unit)
    }

    @Test fun calledOffBeforeItOpenedItNeverSaysItListens() {
        val open = CompletableDeferred<Unit>()
        val seen = mutableListOf<DictationPhase>()
        val d = dictation { _, rec, _, _ -> open.await(); rec(); seen += state.value.dictation.phase; "" }
        d.start(0, 0)
        d.stop()
        open.complete(Unit)
        assertEquals(listOf(DictationPhase.Starting), seen)
    }

    @Test fun whileTheModelLoadsItSaysSoAndStopWaitsForTheWords() {
        val model = CompletableDeferred<Unit>()
        val d = dictation { _, rec, _, load -> rec(); load(Ears.Load.Waiting); model.await(); load(Ears.Load.Ready); "call mum" }
        clock = 1_000
        d.start(0, 0)
        assertTrue(state.value.dictation.cold)
        assertEquals(DictationPhase.Listening, state.value.dictation.phase)
        d.stop()
        assertEquals(DictationPhase.Finishing, state.value.dictation.phase)
        clock = 3_000
        model.complete(Unit)
        assertEquals("Call mum", state.value.draft)
        assertEquals(DictationPhase.Off, state.value.dictation.phase)
        assertFalse(state.value.dictation.cold)
        assertEquals(listOf(Counter.MicTapToOpen to 0, Counter.SpeechReadyOnTap to 1, Counter.MicTapToReady to 2), counted)
    }

    @Test fun stopSaysAtOnceThatTheLastWordsAreComing() {
        val end = CompletableDeferred<Unit>()
        val d = dictation { _, rec, part, load -> load(Ears.Load.Ready); rec(); part("pay the"); end.await(); "pay the invoice" }
        d.start(0, 0)
        assertEquals(DictationPhase.Listening, state.value.dictation.phase)
        d.stop()
        assertEquals(DictationPhase.Finishing, state.value.dictation.phase)
        end.complete(Unit)
        assertEquals("Pay the invoice", state.value.draft)
        assertEquals(DictationPhase.Off, state.value.dictation.phase)
    }

    @Test fun theWaitAfterTheTapIsCountedInFourSteps() {
        assertEquals(listOf(0, 1, 1, 2, 3), listOf(299L, 300L, 999L, 2_999L, 3_000L).map(ComposerDictation.Companion::slotFor))
    }

    @Test fun sendWhileListeningWaitsForTheLastWords() {
        val end = CompletableDeferred<Unit>()
        var sent: String? = null
        val d = dictation { _, rec, part, _ -> rec(); part("pay"); end.await(); "pay the invoice" }
        d.start(0, 0)
        d.finish { sent = state.value.draft }
        assertNull(sent)
        end.complete(Unit)
        assertEquals("Pay the invoice", sent)
    }

    @Test fun onlyTheWordsJustSaidAreHandedOnToBeLookedOver() {
        state.update { it.copy(draft = "Meet at noon") }
        dictation { _, rec, part, _ -> rec(); part("tomorrow"); "tomorrow" }.start(4, 4)
        assertEquals(listOf("tomorrow"), lookedOver)
    }

    @Test fun wordsSentAtOnceAreNotLookedOver() {
        val end = CompletableDeferred<Unit>()
        val d = dictation { _, rec, part, _ -> rec(); part("go"); end.await(); "go" }
        d.start(0, 0)
        d.finish {}
        end.complete(Unit)
        assertTrue(lookedOver.isEmpty())
    }

    @Test fun aFailureNeverSends() {
        val end = CompletableDeferred<Unit>()
        var sent = false
        val d = dictation { _, rec, part, _ -> rec(); part("half"); end.await(); error("engine") }
        d.start(0, 0)
        d.finish { sent = true }
        end.complete(Unit)
        assertFalse(sent)
        assertEquals("Half", state.value.draft)
    }

    @Test fun finishWithNothingListeningRunsAtOnce() {
        var ran = false
        dictation { _, _, _, _ -> "" }.finish { ran = true }
        assertTrue(ran)
    }

    /** Hears until it is stopped, and counts how often it was started. */
    private class UntilStopped(private val words: String) : Hear {
        var starts = 0
        private var end = CompletableDeferred<Unit>()
        override suspend fun hear(stop: AtomicBoolean, onRecording: () -> Unit, onPartial: (String) -> Unit, onLoad: (Ears.Load) -> Unit): String {
            starts++
            end = CompletableDeferred()
            onRecording()
            end.await()
            return words
        }
        fun finish() = end.complete(Unit)
    }

    @Test fun aPickerThatCoversHqClosesTheMicAndItOpensAgainOnTheWayBack() {
        val ears = UntilStopped("see this")
        val d = dictation(ears)
        d.start(0, 0)
        d.expectAway()
        clock = 500
        d.left()
        ears.finish()
        assertEquals("See this", state.value.draft)
        clock = 20_000
        d.returned(locked = false)
        assertEquals(2, ears.starts)
        assertTrue(d.active)
    }

    @Test fun leavingOnTheOwnersOwnNeverReopensTheMic() {
        val ears = UntilStopped("words")
        val d = dictation(ears)
        d.start(0, 0)
        d.left()
        ears.finish()
        d.returned(locked = false)
        assertEquals(1, ears.starts)
    }

    @Test fun aLockedAppOrALongStayAwayKeepsTheMicClosed() {
        val ears = UntilStopped("words")
        val d = dictation(ears)
        for (back in listOf(true to 1_000L, false to ComposerDictation.RESUME_WITHIN_MS + 1)) {
            d.start(0, 0)
            d.expectAway()
            d.left()
            ears.finish()
            clock += back.second
            d.returned(locked = back.first)
        }
        assertEquals(2, ears.starts)
    }

    @Test fun aSecondStartWhileListeningDoesNothing() {
        var starts = 0
        val gate = CompletableDeferred<Unit>()
        val d = dictation { _, rec, _, _ -> starts++; rec(); gate.await(); "x" }
        d.start(0, 0)
        d.start(0, 0)
        assertEquals(1, starts)
        gate.complete(Unit)
    }
}
