package example.hq.spike.ui.helpers

import example.hq.spike.ui.tasks.TasksUi
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** A list that HQ did not answer for must not look like a list with nothing in it. */
class UnansweredTest {
    @Test fun noAnswerYetIsNotUnanswered() {
        assertFalse(TasksUi().unanswered)
        assertFalse(HelpersUi().unanswered)
    }

    @Test fun anAnswerThatNeverCameWithNothingSavedIsUnanswered() {
        assertTrue(TasksUi(loaded = true, offline = true).unanswered)
        assertTrue(HelpersUi(loaded = true, offline = true).unanswered)
    }

    @Test fun anAnswerThatCameIsNotUnansweredEvenWhenEmpty() {
        assertFalse(TasksUi(loaded = true, offline = false).unanswered)
        assertFalse(HelpersUi(loaded = true, offline = false).unanswered)
    }

    @Test fun aLostAnswerAfterAListWasReadKeepsTheList() {
        val task = example.hq.spike.data.HqClient.TaskItem("a", "T-a", "A", "", "to_do", null, null, null, emptyList(), emptyList(), null, 0, 0, null, null, "2026-10-01 10:00:00")
        assertFalse(TasksUi(loaded = true, offline = true, tasks = listOf(task)).unanswered)
    }
}
