package example.hq.spike.control

import android.content.Context
import example.hq.spike.data.HqClient
import example.hq.spike.data.NoteNotFound
import example.hq.spike.data.createNote
import example.hq.spike.data.note
import example.hq.spike.data.saveNote
import java.io.File

/** The audit queue on disk: a private file of rendered lines, newest last, trimmed to [AuditQueue.LIMIT]. */
object ControlAuditFile {
    private const val FILE = "control-audit.log"

    @Synchronized
    fun append(c: Context, line: AuditLine) {
        val file = File(c.filesDir, FILE)
        val q = AuditQueue(lines = if (file.isFile) file.readLines() else emptyList())
        q.add(line)
        file.writeText(q.snapshot().joinToString("\n") + "\n")
    }

    @Synchronized
    fun pending(c: Context): List<String> = File(c.filesDir, FILE).takeIf { it.isFile }?.readLines()?.filter { it.isNotBlank() } ?: emptyList()

    @Synchronized
    fun drop(c: Context, n: Int) {
        val file = File(c.filesDir, FILE)
        val q = AuditQueue(lines = pending(c))
        q.drop(n)
        if (q.snapshot().isEmpty()) file.delete() else file.writeText(q.snapshot().joinToString("\n") + "\n")
    }

    /** Sends what is queued to the owner's vault. Safe to call often: it does nothing when the queue is empty or HQ does not answer. */
    suspend fun flush(c: Context, client: HqClient) {
        val lines = pending(c)
        if (lines.isEmpty()) return
        val prefs = c.getSharedPreferences("control_audit_paths", Context.MODE_PRIVATE)
        val vault = object : AuditVault {
            override suspend fun read(path: String): Pair<String, String?>? = try { client.note(path).let { it.content to it.hash } } catch (e: NoteNotFound) { null }
            override suspend fun create(folder: String, title: String, content: String): String = client.createNote(folder, title, content)
            override suspend fun save(path: String, content: String, base: String?) = client.saveNote(path, content, base)
        }
        val paths = object : AuditPaths {
            override fun get(month: String): String? = prefs.getString(month, null)
            override fun put(month: String, path: String) { prefs.edit().putString(month, path).apply() }
        }
        val written = ControlAuditFlush.run(lines, vault, paths)
        if (written > 0) drop(c, written)
    }
}
