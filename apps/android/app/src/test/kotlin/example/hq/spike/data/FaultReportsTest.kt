package example.hq.spike.data

import org.junit.Assert.assertEquals
import org.junit.Test
import java.io.File
import java.nio.file.Files

class FaultReportsTest {
    private fun dir(): File = Files.createTempDirectory("faults").toFile().apply { deleteOnExit() }

    private fun frame(cls: String, file: String, line: Int) = StackTraceElement(cls, "run", file, line)

    @Test fun aReportNamesTheCauseAndOurOwnLineAndNeverTheMessage() {
        val cause = IllegalStateException("the note called Private plan").apply {
            stackTrace = arrayOf(frame("java.util.ArrayList", "ArrayList.java", 4), frame("example.hq.spike.ui.ChatView", "ChatView.kt", 88))
        }
        val fault = FaultReports.describe(RuntimeException("wrapped", cause), "1.0")
        assertEquals(FaultReports.Fault("java.lang.IllegalStateException", "ChatView.run:88", "1.0"), fault)
    }

    /** A release calls every file "SourceFile": the class and the method still tell one fault from another. */
    @Test fun aReleaseBuildsReportStillSaysWhere() {
        val error = IllegalStateException().apply { stackTrace = arrayOf(StackTraceElement("example.hq.spike.voice.AssistantSession", "open", "SourceFile", 42)) }
        assertEquals("AssistantSession.open:42", FaultReports.describe(error, "1.0").place)
    }

    @Test fun whatIsWaitingIsReadBackAndStaysShort() {
        val files = dir()
        for (i in 1..30) FaultReports.keep(files, FaultReports.Fault("E$i", "A.kt:$i", "1.0"))
        val waiting = FaultReports.waiting(files)
        assertEquals(20, waiting.size)
        assertEquals("E30", waiting.last().what)
        FaultReports.keep(files, FaultReports.Fault("Native crash", "", "1.0"))
        assertEquals("", FaultReports.waiting(files).last().place)
    }
}
