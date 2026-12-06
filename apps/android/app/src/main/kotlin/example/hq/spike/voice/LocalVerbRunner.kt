package example.hq.spike.voice

import android.content.Context
import example.hq.spike.capture.CaptureWords
import example.hq.spike.capture.Outbox
import example.hq.spike.capture.OutboxSender
import example.hq.spike.capture.Queued
import example.hq.spike.capture.Sent
import example.hq.spike.capture.SentLog
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.createReminder
import java.io.IOException
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.UUID
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** How a local verb ended: HQ took it, the phone is keeping it until HQ is back, or it could not be done at all. */
enum class LocalOutcome { Done, Kept, Failed }

/** Does what [LocalVerbs] read, through the same calls and the same outbox the Capture screen uses, so nothing here is a second way to save. */
class LocalVerbRunner(
    private val app: Context,
    private val client: HqClient,
    private val outbox: Outbox,
    private val zone: () -> ZoneId = { ZoneId.systemDefault() },
) {
    suspend fun run(verb: LocalVerb): LocalOutcome = try {
        when (verb) {
            is LocalVerb.Note -> keep(Queued.KIND_NOTE, verb.text, CaptureWords.noteBody(FOLDER, "", verb.text))
            is LocalVerb.Task -> {
                val id = newId()
                keep(Queued.KIND_TASK, verb.title, CaptureWords.taskBody(id, verb.title, "", null, null, emptyList()), id)
            }
            is LocalVerb.Remind -> {
                // A reminder cannot wait on the phone for HQ: it has to be set where it rings, so an HQ that is away is a failure here.
                client.createReminder(verb.title, verb.at.format(AT), zone().id, null, false)
                withContext(Dispatchers.IO) { runCatching { example.hq.spike.ReminderWake.refresh(app.applicationContext, true) } }
                LocalOutcome.Done
            }
        }
    } catch (e: HqUnavailable) {
        LocalOutcome.Failed
    } catch (e: IOException) {
        LocalOutcome.Failed
    }

    /** Saved to the phone first, like Capture, so the thought is never lost; then sent, and removed once HQ has it. */
    private suspend fun keep(kind: String, title: String, payload: org.json.JSONObject, id: String = newId()): LocalOutcome {
        val q = Queued(id, kind, title, payload, System.currentTimeMillis())
        withContext(Dispatchers.IO) { outbox.add(q) }
        return when (val sent = OutboxSender.send(client, q)) {
            is Sent.Done -> {
                withContext(Dispatchers.IO) { OutboxSender.complete(outbox, SentLog.of(app), q, sent.path) }
                LocalOutcome.Done
            }
            // HQ is away or busy with this item: it stays in the outbox and goes when HQ is back.
            Sent.Down, Sent.Busy -> LocalOutcome.Kept
            is Sent.Refused -> LocalOutcome.Failed
        }
    }

    private fun newId() = "capture-" + UUID.randomUUID()

    private companion object {
        const val FOLDER = "Notebooks/Inbox"
        val AT: DateTimeFormatter = DateTimeFormatter.ofPattern("yyyy-MM-dd'T'HH:mm")
    }
}
