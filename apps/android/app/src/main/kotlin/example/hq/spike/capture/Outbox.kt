package example.hq.spike.capture

import android.content.Context
import example.hq.spike.bridge.BridgeSupervisor
import example.hq.spike.home.HqStateFeed
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqServices
import example.hq.spike.data.HqUnavailable
import java.io.File
import java.io.IOException
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.runBlocking
import org.json.JSONArray
import org.json.JSONObject
import example.hq.spike.data.createTask
import example.hq.spike.data.createNote

/**
 * One thing saved on the phone and not yet sent: a note or a task, with what it was made from. Its [id] is made once, when it is saved, and
 * goes to HQ as `client_id` on every try so HQ drops a repeat. [hq] is whose HQ it was saved for: the followed device's id, or blank for
 * this device's own. It is fixed when saved, so a thing never lands in an HQ that was not on the screen then.
 */
data class Queued(val id: String, val kind: String, val title: String, val payload: JSONObject, val createdAt: Long, val failure: String? = null, val hq: String = "") {
    val isNote: Boolean get() = kind == KIND_NOTE

    companion object {
        const val KIND_NOTE = "note"
        const val KIND_TASK = "task"
    }
}

/** Saved to app storage first, so a thought is never lost while HQ is down; the file is replaced whole, never edited in place. */
class Outbox(private val file: File, private val hook: (String) -> Unit = {}) {
    private val lock = Any()

    /** A read error shows an empty list but writes nothing, so a transient fault never overwrites the file. */
    fun all(): List<Queued> = synchronized(lock) { try { read() } catch (e: IOException) { emptyList() } }

    fun add(q: Queued) = synchronized(lock) { write(trimmed(read().filter { it.id != q.id } + q)) }

    /** Over the limit, the oldest refused items go first; a thought still waiting to be sent is never dropped. */
    private fun trimmed(items: List<Queued>): List<Queued> {
        var over = items.size - MAX_ITEMS
        if (over <= 0) return items
        return items.filter { !(it.failure != null && over-- > 0) }
    }

    fun remove(id: String) = synchronized(lock) { hook("remove"); write(read().filter { it.id != id }) }

    fun fail(id: String, why: String) = synchronized(lock) { write(read().map { if (it.id == id) it.copy(failure = why) else it }) }

    /** A failed item tried again: its failure is forgotten so the next flush sends it. */
    fun retry(id: String) = synchronized(lock) { write(read().map { if (it.id == id) it.copy(failure = null) else it }) }

    private fun read(): List<Queued> = try {
        val items = JSONObject(file.readText()).optJSONArray("items") ?: JSONArray()
        (0 until items.length()).mapNotNull { i ->
            val o = items.optJSONObject(i) ?: return@mapNotNull null
            Queued(o.getString("id"), o.getString("kind"), o.optString("title"), o.getJSONObject("payload"), o.optLong("created_at"), if (o.isNull("failure")) null else o.optString("failure"), o.optString("hq"))
        }
    } catch (e: java.io.FileNotFoundException) { missingOrThrow(file, e) } catch (e: org.json.JSONException) { setAside(); emptyList() }

    /** A file that cannot be read is kept as it is, so the next save does not write over what was in it. */
    private fun setAside() {
        runCatching { Files.move(file.toPath(), File(file.path + ".bad").toPath(), StandardCopyOption.REPLACE_EXISTING) }
    }

    private fun write(items: List<Queued>) {
        val arr = JSONArray()
        items.forEach { arr.put(JSONObject().put("id", it.id).put("kind", it.kind).put("title", it.title).put("payload", it.payload).put("created_at", it.createdAt).put("failure", it.failure ?: JSONObject.NULL).put("hq", it.hq)) }
        writeAtomic(file, JSONObject().put("items", arr).toString()) { hook("outbox-move") }
    }

    companion object {
        const val MAX_ITEMS = 200
        @Volatile private var shared: Outbox? = null

        fun of(c: Context): Outbox = shared ?: synchronized(this) { shared ?: Outbox(File(c.applicationContext.filesDir, "outbox.json")).also { shared = it } }
    }
}

/** Java reports an unreadable file as not found too, so only a file that is really absent reads as empty. */
private fun <T> missingOrThrow(file: File, e: java.io.FileNotFoundException): List<T> = if (file.exists()) throw e else emptyList()

/** The file is written whole to a temp file, synced, then moved over the old one; [beforeMove] is a test seam. */
internal fun writeAtomic(file: File, text: String, beforeMove: () -> Unit = {}) {
    val tmp = File(file.path + ".tmp")
    java.io.FileOutputStream(tmp).use { out ->
        out.write(text.toByteArray())
        out.fd.sync()
    }
    beforeMove()
    Files.move(tmp.toPath(), file.toPath(), StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING)
}

/** One thing HQ took: shown in the Sent list. [title] is plain text, cut short. */
data class SentEntry(val id: String, val kind: String, val title: String, val sentAt: Long, val ref: String?)

/** The last [MAX_ENTRIES] sends, newest last. Written before an item leaves the [Outbox], and a second record of the same id changes nothing. */
class SentLog(private val file: File, private val hook: (String) -> Unit = {}) {
    private val lock = Any()

    /** A read error shows an empty list but writes nothing. */
    fun all(): List<SentEntry> = synchronized(lock) { try { read() } catch (e: IOException) { emptyList() } }

    /** Forgets every send; used when the phone disconnects from a server. */
    fun clear() = synchronized(lock) { file.delete(); Unit }

    fun record(q: Queued, ref: String?, now: Long = System.currentTimeMillis()) = synchronized(lock) {
        hook("record")
        val items = read()
        if (items.any { it.id == q.id }) return@synchronized
        write((items + SentEntry(q.id, q.kind, cut(q.title), now, ref)).takeLast(MAX_ENTRIES))
    }

    private fun read(): List<SentEntry> = try {
        val items = JSONObject(file.readText()).optJSONArray("items") ?: JSONArray()
        (0 until items.length()).mapNotNull { i ->
            val o = items.optJSONObject(i) ?: return@mapNotNull null
            try { SentEntry(o.getString("id"), o.getString("kind"), o.optString("title"), o.optLong("sent_at"), if (o.isNull("ref")) null else o.optString("ref")) }
            catch (e: org.json.JSONException) { null }
        }
    } catch (e: java.io.FileNotFoundException) { missingOrThrow(file, e) } catch (e: org.json.JSONException) {
        runCatching { Files.move(file.toPath(), File(file.path + ".bad").toPath(), StandardCopyOption.REPLACE_EXISTING) }
        emptyList()
    }

    private fun write(items: List<SentEntry>) {
        val arr = JSONArray()
        items.forEach { arr.put(JSONObject().put("id", it.id).put("kind", it.kind).put("title", it.title).put("sent_at", it.sentAt).put("ref", it.ref ?: JSONObject.NULL)) }
        writeAtomic(file, JSONObject().put("items", arr).toString()) { hook("sent-move") }
    }

    companion object {
        const val MAX_ENTRIES = 100
        const val MAX_TITLE = 60

        /** Cut to [MAX_TITLE] without leaving half of a surrogate pair. */
        internal fun cut(title: String): String {
            if (title.length <= MAX_TITLE) return title
            val end = if (Character.isHighSurrogate(title[MAX_TITLE - 1])) MAX_TITLE - 1 else MAX_TITLE
            return title.substring(0, end)
        }
        @Volatile private var shared: SentLog? = null

        fun of(c: Context): SentLog = shared ?: synchronized(this) { shared ?: SentLog(File(c.applicationContext.filesDir, "sent.json")).also { shared = it } }
    }
}

/** What happened when one saved item was sent. */
sealed interface Sent {
    data class Done(val path: String?) : Sent
    /** HQ did not answer: the item stays and the next try is later. */
    data object Down : Sent
    /** HQ answered and would not take it: the item stays, marked, until the owner decides. */
    data class Refused(val why: String) : Sent
    /** Another send of this same item is under way. */
    data object Busy : Sent
}

object OutboxSender {
    private val running = AtomicBoolean(false)
    private val inFlight: MutableSet<String> = java.util.concurrent.ConcurrentHashMap.newKeySet()

    /** Claims an item for a send the caller makes itself ([sendHeld]), so a flush does not send it a second time. */
    fun hold(id: String) { inFlight.add(id) }

    /** One send of one item at a time: a second caller for the same item is told it is [Sent.Busy]. */
    suspend fun send(client: HqClient?, q: Queued): Sent {
        if (!inFlight.add(q.id)) return Sent.Busy
        return sendHeld(client, q)
    }

    /** The send for an item already claimed with [hold]; the claim ends with it. A null [client] is an HQ that cannot be reached now. */
    suspend fun sendHeld(client: HqClient?, q: Queued): Sent = try {
        if (client == null) Sent.Down
        else if (q.isNote) Sent.Done(client.createNote(q.payload.getString("folder"), q.payload.getString("title"), q.payload.optString("content"), clientId = q.id, enrichUrl = q.payload.optString("enrich_url").ifEmpty { null }))
        else { client.createTask(JSONObject(q.payload.toString()).put("client_id", q.id)); Sent.Done(null) }
    } catch (e: HqUnavailable) {
        when {
            e.status == 0 || e.status >= HTTP_SERVER || e.status in RETRY_LATER -> Sent.Down
            e.status == HTTP_NOT_FOUND -> Sent.Refused("HQ could not find where it goes")
            else -> Sent.Refused("HQ did not accept it")
        }
    } finally {
        inFlight.remove(q.id)
    }

    /** An item HQ took: logged first, then removed, so a stop between the two resends it once (HQ drops the repeat) and the log ignores the second record. */
    fun complete(box: Outbox, log: SentLog, q: Queued, ref: String?) {
        // The log is a convenience: a failed write must not keep a delivered item in the outbox.
        // A note's path in another HQ opens nothing here, so it is not kept as something to open.
        try { log.record(q, ref.takeIf { q.hq.isEmpty() }) } catch (e: IOException) { runCatching { android.util.Log.w("hq-outbox", "sent log not written: " + e.javaClass.simpleName) } }
        box.remove(q.id)
    }

    suspend fun flush(client: HqClient, box: Outbox, log: SentLog): Int = flush(box, log) { send(client, it) }

    /**
     * The client for the HQ [hq] names (see [Queued.hq]). Null while another device's HQ cannot be reached: its bridge is not up yet, or
     * this device stopped showing it, in which case what was saved for it waits until it is shown again.
     */
    fun clientFor(c: Context, hq: String): HqClient? = when (hq) {
        "" -> HqServices.get(c.applicationContext).background
        BridgeSupervisor.followTarget(c) -> HqStateFeed.followedClient()
        else -> null
    }

    /** Sends what is waiting, oldest first, and leaves an HQ alone once it does not answer. Returns how many went. */
    suspend fun flush(box: Outbox, log: SentLog, send: suspend (Queued) -> Sent): Int {
        var sent = 0
        val silent = HashSet<String>()
        for (q in box.all().filter { it.failure == null }) {
            if (q.hq in silent) continue
            when (val r = send(q)) {
                is Sent.Done -> { complete(box, log, q, r.path); sent++ }
                Sent.Down -> silent.add(q.hq)
                Sent.Busy -> Unit
                is Sent.Refused -> box.fail(q.id, r.why)
            }
        }
        return sent
    }

    /** For the thread that polls HQ and for a save: one flush at a time, on the caller's thread. */
    @JvmStatic
    fun flushNow(c: Context) {
        if (!running.compareAndSet(false, true)) return
        try { runBlocking { flush(Outbox.of(c), SentLog.of(c)) { send(clientFor(c, it.hq), it) } } }
        catch (e: Exception) { android.util.Log.w("hq-outbox", "flush stopped: " + e.javaClass.simpleName) }
        finally { running.set(false) }
    }

    private const val HTTP_SERVER = 500
    private const val HTTP_NOT_FOUND = 404
    /** Unauthorised (a token HQ has not yet accepted), timed out and too many requests wait. So does 409: HQ sends it for a note only while the first send of the same id is still being made (the claim lapses after five minutes); a task has no such claim. */
    private val RETRY_LATER = listOf(401, 408, 409, 429)
}
