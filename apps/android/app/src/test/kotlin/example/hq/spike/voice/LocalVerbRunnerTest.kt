package example.hq.spike.voice

import android.content.Context
import androidx.test.core.app.ApplicationProvider
import example.hq.spike.capture.Outbox
import example.hq.spike.data.HqClient
import java.io.File
import java.time.LocalDateTime
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** With HQ not answering (nothing listens on the port), the phone keeps a note or task and cannot keep a reminder. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class LocalVerbRunnerTest {
    private val app: Context = ApplicationProvider.getApplicationContext()
    private val box = Outbox(File.createTempFile("voice-local", ".json").also { it.delete() })
    private val runner = LocalVerbRunner(app, HqClient({ "t" }, "http://127.0.0.1:1", {}), box)

    @Test fun aNoteIsKeptOnThePhoneForLaterWhenHqIsAway() = runBlocking {
        assertEquals(LocalOutcome.Kept, runner.run(LocalVerb.Note("Buy milk and bread")))
        val q = box.all().single()
        assertTrue(q.isNote)
        assertEquals("Buy milk and bread", q.payload.getString("content"))
        assertEquals("Notebooks/Inbox", q.payload.getString("folder"))
    }

    @Test fun aTaskIsKeptWithItsOwnIdAsTheRepeatGuard() = runBlocking {
        assertEquals(LocalOutcome.Kept, runner.run(LocalVerb.Task("Send the invoice")))
        val q = box.all().single()
        assertEquals("Send the invoice", q.payload.getString("title"))
        assertEquals(q.id, q.payload.getString("external_id"))
    }

    @Test fun aReminderIsNotKeptBecauseItHasToBeSetWhereItRings() = runBlocking {
        assertEquals(LocalOutcome.Failed, runner.run(LocalVerb.Remind("Call Sam", LocalDateTime.of(2026, 12, 8, 17, 0))))
        assertTrue(box.all().isEmpty())
    }
}
