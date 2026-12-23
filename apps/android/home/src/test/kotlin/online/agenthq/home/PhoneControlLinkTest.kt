package online.agenthq.home

import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PhoneControlLinkTest {
    private val acting = HqState(approvals = 0, agents = emptyList(), updatedAt = 1, activeTaskTitle = null,
        newestApprovalTitle = null, acting = true)

    @Test fun onlyALiveAnswerShowsTheStopChip() {
        assertTrue(HqFeed(HqPhase.Live, acting).isActing())
        assertFalse(HqFeed(HqPhase.Reconnecting, acting).isActing())
        assertFalse(HqFeed(HqPhase.Live, acting.copy(acting = false)).isActing())
    }

    @Test fun homeFollowsMeetingAndFocusAndGivesThemBack() {
        assertEquals(Mode.Meeting, followedMode("normal", "meeting"))
        assertEquals(Mode.Focus, followedMode("meeting", "focus"))
        assertEquals(Mode.Normal, followedMode("focus", "normal"))
        assertEquals(Mode.Normal, followedMode("meeting", "night"))
    }

    @Test fun anUnchangedOrUnrelatedPhoneModeLeavesTheOwnersChoice() {
        assertNull(followedMode("meeting", "meeting"))
        assertNull(followedMode("normal", "night"))
        assertNull(followedMode("driving", "normal"))
    }

    @Test fun theLastPhoneModeSurvivesARestart() {
        val directory = Files.createTempDirectory("phone-mode").toFile()
        assertEquals("normal", PhoneModeStore(directory).load())
        assertTrue(PhoneModeStore(directory).save("meeting"))
        assertEquals("meeting", PhoneModeStore(directory).load())
        directory.deleteRecursively()
    }
}
