package example.hq.spike.ui.helpers

import example.hq.spike.R
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** The note and task picker says "Nothing matches" only when HQ looked and found nothing. */
class AttachPickerWordsTest {
    private val typed = StartForm(picking = AttachKind.Note, pickQuery = "prices")

    @Test fun itSaysNothingWhileItLooks() = assertNull(typed.pickSays)

    @Test fun itSaysNothingMatchesOnceHqLooked() = assertEquals(R.string.helpers_attach_none, typed.copy(pickPhase = PickPhase.Done).pickSays)

    @Test fun aSearchHqDidNotAnswerIsNotAnEmptyOne() = assertEquals(R.string.helpers_attach_no_reply, typed.copy(pickPhase = PickPhase.Failed).pickSays)

    @Test fun anEmptyBoxOrAFoundNoteSaysNothing() {
        assertNull(typed.copy(pickQuery = "", pickPhase = PickPhase.Done).pickSays)
        assertNull(typed.copy(pickResults = listOf(Attached("a", "Prices")), pickPhase = PickPhase.Done).pickSays)
    }

    @Test fun aClosedSheetKeepsTheJobAndWhatGoesWithItButNotItsSearch() {
        val form = StartForm(job = "Move the build", harness = "codex", host = "studio", note = Attached("a", "Plan"), picking = AttachKind.Task, pickQuery = "x", error = "HQ did not answer")
        assertEquals(StartForm(job = "Move the build", harness = "codex", host = "studio", note = Attached("a", "Plan")), form.parked())
    }

    @Test fun anEmptySheetOrOneAlreadyStartingKeepsNothing() {
        assertNull(StartForm(harness = "codex").parked())
        assertNull(StartForm(job = "Move the build", busy = true).parked())
    }
}
