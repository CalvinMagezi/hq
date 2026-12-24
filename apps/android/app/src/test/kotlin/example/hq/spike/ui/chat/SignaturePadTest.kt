package example.hq.spike.ui.chat

import org.json.JSONObject
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class SignaturePadTest {
    @Test
    fun a_touch_becomes_pad_units_and_stays_on_the_pad() {
        assertEquals(PadPoint(300f, 100f), SignaturePad.point(150f, 50f, 300, 100))
        assertEquals(PadPoint(0f, 200f), SignaturePad.point(-40f, 900f, 300, 100))
    }

    @Test
    fun what_is_drawn_reads_back_the_same() {
        val drawn = listOf(listOf(PadPoint(10f, 20f), PadPoint(30.5f, 60f)), listOf(PadPoint(1f, 1f)))
        val answer = JSONObject().put("signature", SignaturePad.body(drawn))
        assertEquals(SavedSignature.Strokes(drawn), SignaturePad.parse(answer))
    }

    @Test
    fun nothing_saved_or_nothing_readable_is_no_signature() {
        assertNull(SignaturePad.parse(JSONObject("""{"saved":false,"signature":null}""")))
        assertNull(SignaturePad.parse(JSONObject("""{"signature":{"kind":"strokes","strokes":[["x"]]}}""")))
        assertEquals(SavedSignature.Picture("abc="), SignaturePad.parse(JSONObject("""{"signature":{"kind":"image","png":"abc="}}""")))
    }

    @Test
    fun the_preview_is_framed_around_the_ink() {
        assertArrayEquals(floatArrayOf(2f, 12f, 36f, 56f), SignaturePad.inkBox(listOf(listOf(PadPoint(10f, 20f), PadPoint(30f, 60f)))), 0f)
    }
}
