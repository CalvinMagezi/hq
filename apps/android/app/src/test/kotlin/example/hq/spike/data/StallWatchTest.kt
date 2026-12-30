package example.hq.spike.data

import kotlin.concurrent.thread
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class StallWatchTest {
    private fun frame(cls: String, file: String, line: Int) = StackTraceElement(cls, "run", file, line)

    private val stuck = arrayOf(
        frame("android.os.MessageQueue", "MessageQueue.java", 335),
        frame("androidx.compose.ui.text.Paragraph", "Paragraph.kt", 12),
        frame("example.hq.spike.ui.inbox.InboxViewModel", "InboxViewModel.kt", 290),
    )

    @Test
    fun aThreadThatAnswersIsNotStalled() {
        assertNull(StallWatch.stalledAt({ it.run() }, 1_000) { stuck })
    }

    @Test
    fun aThreadThatDoesNotAnswerIsNamedByHqsOwnLine() {
        val at = StallWatch.stalledAt({ beat -> thread { Thread.sleep(300); beat.run() } }, 20) { stuck }
        assertEquals("InboxViewModel.run:290", at)
    }

    @Test
    fun aStallInsideALibraryIsNamedByTheLibrarysLine() {
        assertEquals("Paragraph.run:12", StallWatch.place(stuck.copyOf(2).requireNoNulls()))
        assertEquals("", StallWatch.place(emptyArray()))
    }

    @Test
    fun aMergedLambdaClassIsNotNamedAsTheLine() {
        val merged = frame("example.hq.spike.data.HqClient\$\$ExternalSyntheticLambda14", "SourceFile", 0)
        assertEquals("InboxViewModel.run:290", StallWatch.place(arrayOf(merged) + stuck))
        assertEquals("", StallWatch.place(arrayOf(merged)))
    }
}
