package online.agenthq.keys

import android.content.ComponentName
import android.os.Bundle
import android.os.Looper
import android.speech.SpeechRecognizer
import android.view.View
import android.view.inputmethod.BaseInputConnection
import java.time.Duration
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowSpeechRecognizer

/** Keys pressed while the mic is on: the words still on their way go in first. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class DictatorTest {
    private val context = RuntimeEnvironment.getApplication()
    private val box = BaseInputConnection(View(context), true)
    private val states = mutableListOf<VoiceState>()
    private val dictator = Dictator(context, { box }, { states.add(it) }, { ComponentName("example.hq", "Recognizer") })

    private val text get() = box.editable.toString()
    private val period: () -> Unit = { box.commitText(".", 1) }

    private fun idle() = shadowOf(Looper.getMainLooper()).idle()
    private fun hq() = shadowOf(ShadowSpeechRecognizer.getLatestSpeechRecognizer())
    private fun words(said: String) = Bundle().apply { putStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION, arrayListOf(said)) }

    private fun listen() {
        dictator.start()
        idle()
        hq().triggerOnReadyForSpeech(Bundle())
    }

    @Test
    fun aKeyWaitsForTheLastWords() {
        listen()
        hq().triggerOnPartialResults(words("see you"))
        assertTrue(dictator.finishThen(period))
        assertEquals("See you", text)
        hq().triggerOnResults(words("see you tomorrow"))
        assertEquals("See you tomorrow.", text)
        assertFalse(dictator.active)
    }

    @Test
    fun keysGoInInTheOrderPressed() {
        listen()
        dictator.finishThen(period)
        dictator.finishThen { box.commitText("!", 1) }
        hq().triggerOnResults(words("yes"))
        assertEquals("Yes.!", text)
    }

    @Test
    fun aKeyAfterTheMicWasTappedOffWaitsToo() {
        listen()
        dictator.stop()
        assertTrue(dictator.finishThen(period))
        hq().triggerOnResults(words("done"))
        assertEquals("Done.", text)
    }

    @Test
    fun withTheMicOffOrNotYetListeningTheCallerTypesTheKey() {
        assertFalse(dictator.finishThen(period))
        dictator.start()
        idle()
        assertFalse(dictator.finishThen(period))
        assertFalse(dictator.active)
        assertEquals("", text)
    }

    @Test
    fun noAnswerStillTypesTheKeyAfterTheWordsShown() {
        listen()
        hq().triggerOnPartialResults(words("half a"))
        dictator.finishThen(period)
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(LAST_WORDS_WAIT_MS))
        assertEquals("Half a.", text)
        assertFalse(dictator.active)
    }

    @Test
    fun aFailureStillTypesTheKeyAndSaysNothing() {
        listen()
        dictator.finishThen(period)
        hq().triggerOnError(SpeechRecognizer.ERROR_NO_MATCH)
        assertEquals(".", text)
        assertEquals(VoiceState.Off, states.last())
    }

    @Test
    fun aMissingModelOrMicIsOneTapFromFixedAndOtherFailuresAreNot() {
        for ((error, setup) in listOf(
            SpeechRecognizer.ERROR_LANGUAGE_UNAVAILABLE to true,
            SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS to true,
            SpeechRecognizer.ERROR_RECOGNIZER_BUSY to false,
        )) {
            listen()
            hq().triggerOnError(error)
            assertEquals(setup, (states.last() as VoiceState.Problem).setup)
        }
        val open = voiceSetupIntent()
        assertEquals("online.agenthq.action.VOICE_SETUP", open.action)
        assertEquals("online.agenthq.app", open.`package`)
    }

    @Test
    fun whenTheBoxGoesWaitingKeysAreForgotten() {
        listen()
        hq().triggerOnPartialResults(words("bye"))
        dictator.finishThen(period)
        dictator.drop()
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(LAST_WORDS_WAIT_MS))
        assertEquals("Bye", text)
    }
}
