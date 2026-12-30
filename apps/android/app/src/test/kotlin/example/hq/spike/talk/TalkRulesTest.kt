package example.hq.spike.talk

import android.media.AudioDeviceInfo
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TalkRulesTest {
    @Test fun theVoiceTakesTheCareThePhoneHasTimeFor() {
        // A line of 2 seconds may take one second to make.
        assertEquals(8, TalkCare.rounds(few = 300, more = 400, lineMs = 2_000))
        assertEquals(5, TalkCare.rounds(few = 700, more = 1_000, lineMs = 2_000))
        assertEquals(3, TalkCare.rounds(few = 3_000, more = 5_000, lineMs = 2_000))
        assertEquals("a slower first line says nothing about care", 8, TalkCare.rounds(few = 500, more = 400, lineMs = 2_000))
    }

    @Test fun usualWaitsNeedAFewAnswers() {
        var kept = ""
        for (ms in listOf(900L, 1_000L, 1_100L, 5_000L)) kept = TalkUsual.add(kept, ms)
        assertNull(TalkUsual.of(kept))
        kept = TalkUsual.add(kept, 1_200)
        assertEquals(TalkUsual.Usual(1_100, 5_000), TalkUsual.of(kept))
        repeat(300) { kept = TalkUsual.add(kept, 700) }
        assertEquals(200, kept.split(',').size)
        assertEquals(TalkUsual.Usual(700, 700), TalkUsual.of(kept))

        var parts = ""
        for (think in listOf(900L, 4_000L, 1_000L, 1_100L)) parts = TalkUsual.addParts(parts, TalkWaits(300, 20, think, 200))
        assertNull(TalkUsual.parts(parts))
        parts = TalkUsual.addParts(parts, TalkWaits(300, 20, 5_000, 900))
        assertEquals(TalkUsual.Parts(320, 1_100, 200), TalkUsual.parts(parts))
    }

    @Test fun onlyWhatIsInTheEarsCountsAsEarbuds() {
        assertTrue(TalkSound.inEars(AudioDeviceInfo.TYPE_WIRED_HEADSET, ""))
        assertTrue(TalkSound.inEars(AudioDeviceInfo.TYPE_BLUETOOTH_A2DP, "Galaxy Buds2"))
        assertFalse(TalkSound.inEars(AudioDeviceInfo.TYPE_BLUETOOTH_A2DP, "Kitchen speaker"))
        assertFalse(TalkSound.inEars(AudioDeviceInfo.TYPE_BUILTIN_SPEAKER, "SM-A325F"))
    }

    @Test fun theVoicesNativeCodeFindsWhatItCallsBack() {
        val method = GoOn::class.java.getMethod("invoke", FloatArray::class.java)
        assertEquals(Integer::class.java, method.returnType)
        assertEquals(0, GoOn { false }(FloatArray(1)))
    }

    @Test fun theQuietBeforeALineIsCut() {
        assertEquals(160 + 50, SupertonicVoice.fromFirstSound(FloatArray(1_000) + FloatArray(50) { 0.4f }, 16_000).size)
        assertEquals(0, SupertonicVoice.fromFirstSound(FloatArray(100), 16_000).size)
    }

    @Test fun aLineToSayComesWithHowItIsReadOut() {
        val say = TalkWire.read("""{"do":"say","reply":4294967296,"text":"At 14:30.","aloud":"At two thirty."}""")
        assertEquals(TalkLine.Do(TalkCommand.Say(TalkWire.OWN_REPLIES_FROM, "At 14:30.", "At two thirty.")), say)
        assertEquals(TalkLine.Do(TalkCommand.Say(1, "Hi.", "Hi.")), TalkWire.read("""{"do":"say","reply":1,"text":"Hi."}"""))
        assertNull(TalkWire.read("""{"do":"dance"}"""))
        assertTrue(TalkWire.read("""{"show":"muted","on":true}""") is TalkLine.Show)
        assertEquals(TalkLine.On("t"), TalkWire.read("""{"on":"t"}"""))
        assertEquals(TalkLine.On("t", "vendor"), TalkWire.read("""{"on":"t","cloud":"vendor"}"""))
    }

    /** The names `crates/hq-talk/src/wire.rs` reads. `live_tests.rs` in hq-web sends the same lines to the real thing. */
    @Test fun eventsHaveTheNamesHqReads() {
        fun check(line: String, e: TalkEvent) = assertEquals(JSONObject(line).toString(), TalkWire.write(e).toString())
        check("""{"event":"heard","turn":1,"text":"Hi"}""", TalkEvent.Heard(1, "Hi"))
        check("""{"event":"cut_in","reply":2,"heard":"It"}""", TalkEvent.CutIn(2, "It"))
        check("""{"event":"sounding","reply":1,"waits":{"turn":1,"words":2,"think":3,"voice":4}}""", TalkEvent.Sounding(1, TalkWaits(1, 2, 3, 4)))
        check("""{"event":"failed","why":"no_microphone","detail":""}""", TalkEvent.Failed(TalkTrouble.NoMicrophone, ""))
        assertNull("how loud a person is stays on the phone", TalkWire.write(TalkEvent.Level(3)))
    }
}
