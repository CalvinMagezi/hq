package online.agenthq.home

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SentAnswerTest {
    private val approval = HqApproval("a1", "Helper", "Publish the weekly note")
    private val ask = HqAsk("q1", "Which day?", "day", listOf(HqAskChoice("mon", "Monday")))
    private val listed = HqState(approvals = 2, agents = emptyList(), updatedAt = 1_000, approvalItems = listOf(approval), askItems = listOf(ask))

    @Test fun otherNewsFromHqLeavesTheAnswerOnItsWay() {
        val sent = SentAnswer.to("a1", listed)
        assertFalse(sent.answered(listed.copy(updatedAt = 2_000, tasksRunning = 3)))
        assertFalse("nothing to read says nothing", sent.answered(null))
    }

    @Test fun itIsDoneWhenHqNoLongerListsIt() {
        assertTrue(SentAnswer.to("a1", listed).answered(listed.copy(approvalItems = emptyList())))
        assertTrue(SentAnswer.to("q1", listed).answered(listed.copy(askItems = emptyList())))
        // The same request moved on to its next question, so that one can be answered too.
        assertTrue(SentAnswer.to("q1", listed).answered(listed.copy(askItems = listOf(ask.copy(questionId = "time")))))
    }

    @Test fun aNewFailureBringsTheButtonsBackAndAnOldOneDoesNot() {
        val again = SentAnswer.to("a1", listed.copy(approvalErrorAt = 500))
        assertFalse(again.answered(listed.copy(approvalErrorAt = 500)))
        assertFalse(again.answered(listed))
        assertTrue(again.answered(listed.copy(approvalErrorAt = 900)))
    }
}
