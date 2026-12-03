package example.hq.spike.ui.chat

import example.hq.spike.R
import example.hq.spike.data.ToolStep
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

class LiveWordsTest {
    @Test
    fun aRunningStepKeepsItsNameInTheLiveSentence() {
        val fetch = ToolWords.line(ToolStep("c1", "web_fetch", """{"url":"https://www.vercel.com/blog"}""", null, null))
        assertEquals(StepLine(R.string.step_web_fetch_site, "vercel.com"), fetch)
        assertEquals(StepLine(R.string.live_step_web_fetch_site, "vercel.com"), LiveWords.present(fetch))
        val search = ToolWords.line(ToolStep("c2", "web_search", """{"query":"vercel boards"}""", null, null))
        assertEquals(StepLine(R.string.live_step_web_search_for, "vercel boards"), LiveWords.present(search))
    }

    @Test
    fun everyLineTheTableCanMakeFromACommonToolHasLiveWords() {
        val tools = listOf("web_search", "vault_read", "vault_write_note", "task_list", "task_create", "load_skill", "bash", "read_file", "git_diff", "vault_move")
        tools.forEach { name -> assertNotNull(name, LiveWords.present(ToolWords.line(ToolStep("c", name, null, null, null)))) }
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
    }
}
