package example.hq.spike.ui.shell

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The place kept before an update is used once, by the first start of the new version, soon after. */
class ResumePointTest {
    private val hour = 60L * 60 * 1000
    private val now = 100 * hour

    @Test fun theFirstStartOfANewerVersionSoonAfterResumes() {
        assertTrue(ResumePoint.shouldResume(savedCode = 10, savedAt = now - hour, nowCode = 11, now = now))
    }

    @Test fun theSameVersionNeverResumesSoANormalStartOpensAsItAlwaysDoes() {
        assertFalse(ResumePoint.shouldResume(savedCode = 11, savedAt = now - hour, nowCode = 11, now = now))
        assertFalse(ResumePoint.shouldResume(savedCode = 12, savedAt = now - hour, nowCode = 11, now = now))
    }

    @Test fun anOldVisitIsNotResumed() {
        assertTrue(ResumePoint.shouldResume(10, now - 6 * hour, 11, now))
        assertFalse(ResumePoint.shouldResume(10, now - 6 * hour - 1, 11, now))
    }

    @Test fun nothingKeptOrAClockSetBackIsNotResumed() {
        assertFalse(ResumePoint.shouldResume(0, now - hour, 11, now))
        assertFalse(ResumePoint.shouldResume(10, 0, 11, now))
        assertFalse(ResumePoint.shouldResume(10, now + hour, 11, now))
    }
}
