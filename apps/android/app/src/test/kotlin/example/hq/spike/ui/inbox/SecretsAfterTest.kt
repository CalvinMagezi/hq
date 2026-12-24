package example.hq.spike.ui.inbox

import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.PendingSecret
import org.junit.Assert.assertEquals
import org.junit.Test

/** A secret card must not vanish, with what was typed into it, because one check for new ones failed. */
class SecretsAfterTest {
    private val shown = listOf(PendingSecret("1", null, "studio", "env_file", "~/work/shop", ".env.local", emptyList(), "The test needs a key", "2099-01-01T00:00:00Z"))

    @Test fun aFailedCheckKeepsTheCard() = assertEquals(shown, secretsAfter(HqUnavailable("timeout"), shown))

    @Test fun anOlderHqWithoutTheListHasNone() = assertEquals(emptyList<PendingSecret>(), secretsAfter(HqUnavailable("no such route", status = 404), shown))
}
