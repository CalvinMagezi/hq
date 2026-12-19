package example.hq.spike.ui.helpers

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import example.hq.spike.data.EdgeDiffFile
import example.hq.spike.data.EdgeDiffSummary
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h800dp-xxhdpi")
class EdgeDiffCardTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun rendersAddedRemovedCountsOutOfScopeBadgesAndWiresMergeAndFollowUp() {
        var mergeClicks = 0
        var followUpClicks = 0
        val summary = EdgeDiffSummary(
            totalAdded = 12,
            totalRemoved = 4,
            files = listOf(
                EdgeDiffFile(
                    path = "src/auth.rs",
                    added = 10,
                    removed = 2,
                    outOfScope = false,
                    hunks = listOf("-old_check()", "+new_check()"),
                ),
                EdgeDiffFile(
                    path = "Cargo.toml",
                    added = 2,
                    removed = 2,
                    outOfScope = true,
                    hunks = listOf("+extra = \"1\""),
                ),
            ),
        )

        rule.setContent {
            HqTheme {
                EdgeDiffCard(
                    summary = summary,
                    prUrl = "https://github.com/owner/hq/pull/42",
                    branch = "hq/edge-011",
                    onApproveMerge = { mergeClicks++ },
                    onFollowUp = { followUpClicks++ },
                )
            }
        }

        rule.onNodeWithTag("edge_diff_card").assertIsDisplayed()
        rule.onNodeWithText("+12").assertIsDisplayed()
        rule.onNodeWithText("-4").assertIsDisplayed()
        rule.onNodeWithText("src/auth.rs").assertIsDisplayed()
        rule.onNodeWithText("Cargo.toml").assertIsDisplayed()
        rule.onNodeWithTag("edge_diff_out_of_scope_banner").assertIsDisplayed()
        rule.onNodeWithTag("edge_diff_out_of_scope_badge").assertIsDisplayed()
        rule.onNodeWithText("+new_check()").assertIsDisplayed()

        rule.onNodeWithTag("edge_diff_approve_merge").performClick()
        rule.onNodeWithTag("edge_diff_follow_up").performClick()
        assertEquals(1, mergeClicks)
        assertEquals(1, followUpClicks)
    }

    @Test
    fun hidesApproveMergeWhenPrUrlIsMissing() {
        val summary = EdgeDiffSummary(
            totalAdded = 3,
            totalRemoved = 1,
            files = listOf(EdgeDiffFile("src/lib.rs", 3, 1, outOfScope = false)),
        )

        rule.setContent {
            HqTheme {
                EdgeDiffCard(
                    summary = summary,
                    prUrl = null,
                    branch = "hq/wip",
                    onApproveMerge = {},
                    onFollowUp = {},
                )
            }
        }

        rule.onNodeWithTag("edge_diff_approve_merge").assertDoesNotExist()
        rule.onNodeWithTag("edge_diff_out_of_scope_banner").assertDoesNotExist()
        rule.onNodeWithTag("edge_diff_follow_up").assertIsDisplayed()
    }
}
