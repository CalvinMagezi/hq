package example.hq.spike.ui.settings

import android.app.Notification
import android.app.NotificationManager
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.net.Uri
import android.os.BatteryManager
import android.os.PowerManager
import android.provider.DocumentsContract
import example.hq.spike.NoticeIds
import example.hq.spike.AlertPoster
import example.hq.spike.HubService
import example.hq.spike.R
import example.hq.spike.safe.BackupSetup
import example.hq.spike.safe.MirrorCore
import example.hq.spike.safe.MirrorFolder
import example.hq.spike.safe.MirrorOutcome
import example.hq.spike.safe.MirrorResult
import example.hq.spike.safe.MirrorState
import example.hq.spike.safe.NotesCopy
import example.hq.spike.ui.shell.Words
import java.io.File
import java.io.IOException
import java.io.OutputStream
import java.time.Instant
import java.util.concurrent.atomic.AtomicBoolean

/** What the backup card says about the folder copies go to. */
data class MirrorFacts(val folder: String? = null, val problem: MirrorOutcome? = null, val onPhone: Boolean = false)

/**
 * Copies each new backup that HQ makes on the phone into a folder the owner chose once (the system's folder picker, with the right to
 * write there kept). The copy is the encrypted file as it is, so the folder holds nothing a stranger can read. It runs when the owner picks
 * the folder, when Settings opens and about once an hour while the hub runs, and waits while the battery is low and not charging.
 * The decisions are in [MirrorCore]; this is the part that talks to Android.
 */
object BackupMirror {
    /** The folder keeps a week of history. The phone keeps [BackupSetup.KEEP_ON_PHONE]. */
    const val KEEP_IN_FOLDER = 7

    private const val FIRST_DELAY_MS = 120_000L
    private const val POLL_MS = 3_600_000L
    private const val WAKE_MAX_MS = 30L * 60 * 1000
    private const val PERCENT = 100
    private const val REMINDED = "backup-reminded"
    private const val FIRST_SEEN = "backup-first-seen"
    private val running = AtomicBoolean(false)

    @Volatile private var cancel = false

    fun facts(filesDir: File): MirrorFacts = MirrorState.read(filesDir)?.let { MirrorFacts(it.name, it.problem, it.onPhone) } ?: MirrorFacts()

    /** Keeps the right to the folder [tree] across restarts and remembers it. False when the system would not keep the right. */
    fun choose(context: Context, tree: Uri): Boolean {
        val app = context.applicationContext
        val resolver = app.contentResolver
        val flags = Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
        try {
            resolver.takePersistableUriPermission(tree, flags)
        } catch (_: SecurityException) {
            return false
        }
        val rootId = try { DocumentsContract.getTreeDocumentId(tree) } catch (_: IllegalArgumentException) { return false }
        val name = displayName(app, tree, rootId) ?: rootId.substringAfterLast(':').ifBlank { rootId }
        val old = MirrorState.read(app.filesDir)
        try {
            MirrorState.write(app.filesDir, MirrorState(tree.toString(), name, NotesCopy.onThisPhone(tree.authority, rootId)))
        } catch (_: IOException) {
            return false
        }
        // The folder it replaces is let go, so the phone does not keep a right to a place nobody uses.
        old?.takeIf { it.tree != tree.toString() }?.let { runCatching { resolver.releasePersistableUriPermission(Uri.parse(it.tree), flags) } }
        return true
    }

    private fun displayName(app: Context, tree: Uri, rootId: String): String? = try {
        app.contentResolver.query(
            DocumentsContract.buildDocumentUriUsingTree(tree, rootId), arrayOf(DocumentsContract.Document.COLUMN_DISPLAY_NAME), null, null, null,
        )?.use { c -> if (c.moveToFirst()) c.getString(0)?.takeIf { it.isNotBlank() } else null }
    } catch (_: Exception) {
        null
    }

    fun stop() {
        cancel = true
    }

    /**
     * One pass: copies what is new and records how it went. Blocking, so call it off the main thread. Returns null when no folder is chosen
     * or another pass is already running.
     */
    fun run(context: Context): MirrorResult? {
        val app = context.applicationContext
        val files = app.filesDir
        val state = MirrorState.read(files) ?: return null
        if (!running.compareAndSet(false, true)) return null
        val lock = app.getSystemService(PowerManager::class.java)?.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "hq:backup-copy")
        try {
            lock?.acquire(WAKE_MAX_MS)
            cancel = false
            val result = try {
                MirrorCore.run(File(files, BackupSetup.DIR), SafFolder(app, Uri.parse(state.tree)), KEEP_IN_FOLDER) { cancel }
            } catch (_: IllegalArgumentException) {
                // An address the system no longer understands is a folder that is gone.
                MirrorResult(MirrorOutcome.PlaceGone)
            }
            record(files, state, result)
            return result
        } finally {
            if (lock?.isHeld == true) lock.release()
            running.set(false)
        }
    }

    private fun record(files: File, state: MirrorState, r: MirrorResult) {
        val now = System.currentTimeMillis()
        when (r.outcome) {
            MirrorOutcome.Copied -> NotesCopy.recordCopy(files, now, state.onPhone)
            // Already there: the copy is as old as the backup, and an older note of a copy must not replace a newer one.
            MirrorOutcome.UpToDate -> if (r.archiveMs > (NotesCopy.lastCopyOffPhone(files) ?: 0L)) NotesCopy.recordCopy(files, r.archiveMs, state.onPhone)
            else -> Unit
        }
        if (r.outcome != MirrorOutcome.NothingYet && r.outcome != MirrorOutcome.Cancelled) {
            runCatching { MirrorState.write(files, state.with(r.outcome)) }
        }
    }

    /** True when the battery is low and the phone is not charging: the copy can wait an hour. */
    private fun batteryWaits(app: Context): Boolean {
        val i = app.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED)) ?: return false
        val level = i.getIntExtra(BatteryManager.EXTRA_LEVEL, -1)
        val scale = i.getIntExtra(BatteryManager.EXTRA_SCALE, -1)
        val status = i.getIntExtra(BatteryManager.EXTRA_STATUS, -1)
        val charging = status == BatteryManager.BATTERY_STATUS_CHARGING || status == BatteryManager.BATTERY_STATUS_FULL
        return MirrorCore.waitForBattery(if (level >= 0 && scale > 0) level * PERCENT / scale else null, charging)
    }

    /** The hub's hourly pass, started once with the service: copy when there is something new, then remind when nothing recent is off the phone. */
    fun watch(context: Context, alive: () -> Boolean) {
        val app = context.applicationContext
        if (!sleep(FIRST_DELAY_MS)) return
        while (alive()) {
            try {
                if (!batteryWaits(app)) run(app)
                remind(app)
            } catch (_: Exception) {
                // A folder or provider that misbehaves must not end the loop that notices it.
            }
            if (!sleep(POLL_MS)) return
        }
    }

    private fun sleep(ms: Long): Boolean = try { Thread.sleep(ms); true } catch (_: InterruptedException) { false }

    /** Marks the moment backups were turned on, which the reminder counts from until the first copy is off the phone. */
    fun markTurnedOn(filesDir: File) {
        runCatching { File(filesDir, FIRST_SEEN).writeText(System.currentTimeMillis().toString()) }
    }

    private fun remind(app: Context) {
        val files = app.filesDir
        val enabled = runCatching { File(files, "hqhome/config.yaml").readText() }.getOrNull()?.let { BackupWords.parseConfig(it) }?.enabled == true
        if (!enabled) return
        val setUp = runCatching { File(files, FIRST_SEEN).readText().trim().toLong() }.getOrNull()
        val off = NotesCopy.lastCopyOffPhone(files)
        val now = System.currentTimeMillis()
        val last = runCatching { File(files, REMINDED).readText().trim().toLong() }.getOrNull()
        if (!MirrorCore.reminderDue(off, setUp, last, now)) return
        val w = Words.of(app)
        val body = off?.let { w.s(R.string.bk_notice_body, BackupWords.age(w, it, Instant.ofEpochMilli(now))) } ?: w.s(R.string.bk_notice_body_none)
        val tap = AlertPoster.open(app, LINK)
        val n = Notification.Builder(app, AlertPoster.UPDATES).setSmallIcon(HubService.statIcon(app)).setContentTitle(w.s(R.string.bk_notice_title))
            .setContentText(body).setContentIntent(tap).setAutoCancel(true).setOnlyAlertOnce(true).build()
        app.getSystemService(NotificationManager::class.java)?.notify(NoticeIds.BACKUP, n)
        runCatching { File(files, REMINDED).writeText(now.toString()) }
    }

    const val LINK = "hq://settings/backup"

    /** The owner's chosen folder as a [MirrorFolder] over the system's document tree. */
    private class SafFolder(private val app: Context, private val tree: Uri) : MirrorFolder {
        private val resolver = app.contentResolver
        private val rootId = DocumentsContract.getTreeDocumentId(tree)
        private val rootUri = DocumentsContract.buildDocumentUriUsingTree(tree, rootId)
        private var created: Pair<String, Uri>? = null

        private class Child(val id: String, val name: String, val size: Long)

        private fun children(): List<Child> {
            val out = ArrayList<Child>()
            try {
                val cursor = resolver.query(
                    DocumentsContract.buildChildDocumentsUriUsingTree(tree, rootId),
                    arrayOf(
                        DocumentsContract.Document.COLUMN_DOCUMENT_ID, DocumentsContract.Document.COLUMN_DISPLAY_NAME,
                        DocumentsContract.Document.COLUMN_SIZE, DocumentsContract.Document.COLUMN_MIME_TYPE,
                    ),
                    null, null, null,
                ) ?: throw IOException("the folder did not answer")
                cursor.use { c ->
                    while (c.moveToNext()) {
                        if (c.getString(MIME) == DocumentsContract.Document.MIME_TYPE_DIR) continue
                        out += Child(c.getString(ID), c.getString(NAME).orEmpty(), if (c.isNull(SIZE)) -1L else c.getLong(SIZE))
                    }
                }
            } catch (e: SecurityException) {
                throw IOException("the right to the folder was taken back", e)
            } catch (e: IllegalArgumentException) {
                throw IOException("the folder is gone", e)
            } catch (e: UnsupportedOperationException) {
                throw IOException("the folder cannot be read", e)
            }
            return out
        }

        private fun uriOf(child: Child) = DocumentsContract.buildDocumentUriUsingTree(tree, child.id)

        override fun list(): List<MirrorFolder.Item> = children().map { MirrorFolder.Item(it.name, it.size) }

        override fun create(name: String): OutputStream {
            val doc = try {
                DocumentsContract.createDocument(resolver, rootUri, "application/octet-stream", name)
            } catch (e: Exception) {
                throw IOException("the folder would not take a file", e)
            } ?: throw IOException("the folder would not take a file")
            created = name to doc
            return resolver.openOutputStream(doc, "w") ?: throw IOException("the file would not open")
        }

        override fun rename(from: String, to: String): Boolean {
            val child = try { children().firstOrNull { it.name == from } } catch (_: IOException) { null } ?: return false
            return try {
                DocumentsContract.renameDocument(resolver, uriOf(child), to) != null
            } catch (_: Exception) {
                false
            }
        }

        override fun delete(name: String): Boolean {
            val child = try { children().firstOrNull { it.name == name } } catch (_: IOException) { null }
            val uri = child?.let(::uriOf) ?: created?.takeIf { it.first == name }?.second ?: return false
            return try {
                DocumentsContract.deleteDocument(resolver, uri)
            } catch (_: Exception) {
                false
            }
        }

        override fun freeBytes(): Long? = BackupCopy.freeBytes(app, rootUri)

        private companion object {
            const val ID = 0
            const val NAME = 1
            const val SIZE = 2
            const val MIME = 3
        }
    }
}
