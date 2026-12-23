package example.hq.spike.ui.settings

import example.hq.spike.finance.FinanceReviewFields
import example.hq.spike.finance.FinanceReviewResult
import example.hq.spike.finance.FinanceReviewRow
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test

class FinanceReviewStateTest {
    @Test fun reloadRebasesOnlyEditedFieldsAndKeepsStaleEditsUntilExplicitConfirmation() = runBlocking {
        val first = row("first")
        val second = row("second")
        val applied = row("applied")
        var rows = listOf(first, second, applied)
        val state = ReviewState({ rows }) { edits ->
            assertEquals(2, edits.length())
            assertEquals("before", edits.getJSONObject(0).getString("rev"))
            rows = listOf(
                first.copy(rev = "after", category = "food", flow = "loan_out"),
                second.copy(rev = "after", category = "rent", flow = "inflow"),
            )
            listOf(FinanceReviewResult.Stale, FinanceReviewResult.Applied)
        }

        state.load()
        state.drafts[0].fields = FinanceReviewFields("transport", first.flow)
        state.drafts[1].fields = FinanceReviewFields(second.category, "cashout")
        state.drafts[0].selected = true
        state.confirm(listOf(state.drafts[0], state.drafts[2]))

        assertEquals(listOf(first to FinanceReviewResult.Stale), state.unresolved)
        assertEquals(listOf("first", "second"), state.drafts.map { it.row.key })
        assertEquals("after", state.drafts[0].row.rev)
        assertEquals(FinanceReviewFields("transport", "loan_out"), state.drafts[0].fields)
        assertEquals(FinanceReviewFields("rent", "cashout"), state.drafts[1].fields)
        assertFalse(state.drafts[0].selected)
    }

    @Test fun reloadDoesNotCopyAnEditOntoAmbiguousKeys() = runBlocking {
        val original = row("duplicate")
        var rows = listOf(original)
        val state = ReviewState({ rows }) { error("unexpected confirmation") }
        state.load()
        state.drafts.single().fields = FinanceReviewFields("transport", original.flow)

        rows = listOf(original.copy(rev = "one"), original.copy(rev = "two"))
        state.load()

        assertEquals(List(2) { FinanceReviewFields(original.category, original.flow) }, state.drafts.map { it.fields })
    }

    private fun row(key: String) = FinanceReviewRow(
        key, "before", "2026-01-01", "12:00", "mtn", "123456", "100", "unknown", "outflow",
    )
}
