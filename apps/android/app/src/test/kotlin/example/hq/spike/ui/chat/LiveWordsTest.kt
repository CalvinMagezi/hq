package example.hq.spike.ui.chat

import example.hq.spike.R
import example.hq.spike.data.StepWords
import example.hq.spike.data.ToolStep
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

class LiveWordsTest {
    @Test
    fun aRunningStepKeepsItsNamesInTheLiveSentence() {
        val words = StepWords("web_fetch_site", mapOf("site" to "example.com"))
        val fetch = ToolWords.line(ToolStep("c1", "web_fetch", null, null, null, words))
        assertEquals(StepLine(R.string.step_web_fetch_site, listOf("example.com")), fetch)
        assertEquals(StepLine(R.string.live_step_web_fetch_site, listOf("example.com")), LiveWords.present(fetch))
    }

    @Test
    fun everyLineHqCanSendHasLiveWords() {
        STEP_STRINGS.forEach { (key, res) -> assertNotNull(key, LiveWords.present(StepLine(res.done))) }
        assertNotNull(LiveWords.present(ToolWords.line(ToolStep("c", "unknown_tool", null, null, null))))
    }

    @Test
    fun aLineWithNoLiveWordsFallsBackToNull() {
        assertNull(LiveWords.present(StepLine(R.string.chat_working)))
    }

    @Test
    fun theIdleLineNamesThePhase() {
        assertEquals(R.string.chat_live_writing, LiveWords.idle(writing = true, done = 3))
        assertEquals(R.string.chat_live_reading, LiveWords.idle(writing = false, done = 0))
        assertEquals(R.string.chat_live_next_step, LiveWords.idle(writing = false, done = 2))
        val ran = StepLine(R.string.step_program_on, listOf("git", "laptop"))
        assertEquals(R.string.chat_live_after_computer, LiveWords.idle(writing = false, done = 2, last = ran))
        val searched = StepLine(R.string.step_web_search)
        assertEquals(R.string.chat_live_after_web, LiveWords.idle(writing = false, done = 1, last = searched))
    }
}
