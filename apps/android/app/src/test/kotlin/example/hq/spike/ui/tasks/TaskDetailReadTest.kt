package example.hq.spike.ui.tasks

import example.hq.spike.data.HqClient.TaskItem
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** A task page whose sub-tasks or comments HQ did not send says so, instead of looking like a task that has none. */
class TaskDetailReadTest {
    private fun task(id: String) = TaskItem(id, id, "Task $id", "", "to_do", null, null, null, emptyList(), emptyList(), null, 0, 0, null, null, "")
    private val open = TaskDetail(task("a"))

    @Test fun nothingIsCountedWhileThePageLoads() {
        assertFalse(open.subsKnown)
    }

    @Test fun aTaskWithNoSubTasksIsKnownToHaveNone() {
        val d = open.read(emptyList(), emptyList(), null, "missing")
        assertTrue(d.subsKnown)
        assertNull(d.error)
    }

    @Test fun anUnansweredPartIsSaidAndNotCounted() {
        val d = open.read(null, emptyList(), null, "missing")
        assertFalse(d.subsKnown)
        assertEquals("missing", d.error)
        assertFalse(d.loading)
    }

    @Test fun missingCommentsAreSaidWhileTheSubTasksStillCount() {
        val d = open.read(listOf(task("b")), null, null, "missing")
        assertTrue(d.subsKnown)
        assertEquals("missing", d.error)
        assertEquals(1, d.subtasks.size)
    }
}
