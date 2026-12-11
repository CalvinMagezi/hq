package example.hq.spike.ui.chat

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class BumpEffectTest {
    @Test fun aCountThatWentUpIsATap() {
        assertTrue(Bump.rose(seen = 0, now = 1))
        assertTrue(Bump.rose(seen = 4, now = 5))
    }

    @Test fun aCountThatWasAlreadyThereWhenTheScreenCameOnIsNotATap() {
        // The view model keeps its counts for as long as the app lives; a screen that comes back starts from what it finds.
        assertFalse(Bump.rose(seen = 7, now = 7))
    }

    @Test fun aCountThatResetIsNotATap() {
        assertFalse(Bump.rose(seen = 3, now = 0))
    }
}
