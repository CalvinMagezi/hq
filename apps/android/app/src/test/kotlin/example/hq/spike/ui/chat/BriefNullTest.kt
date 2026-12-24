package example.hq.spike.ui.chat

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** Runs on Android's own org.json, which reads a JSON null as the word "null"; the library the plain tests use does not. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class BriefNullTest {
    @Test fun aRowWithNothingToStartIsNotATaskCalledNull() {
        val body = """{"brief":{"id":"b","slot":"morning","brief":{"headline":"h","groups":[{"section":"needs_you","more":0,"rows":[
            {"key":"a","text":"1 request","open":"inbox","start":null},{"key":"b","text":"T-1 waits","open":"task:T-1","start":null,"act":null}]}]}}}"""
        val b = Briefs.parse(body)!!
        assertEquals(emptyList<String>(), Briefs.startIds(b))
        b.groups.single().rows.forEach { assertNull(it.act) }
        assertEquals(Briefs.Foot.GotIt, Briefs.foot(open = false, canStart = Briefs.startIds(b).isNotEmpty()).first())
    }
}
