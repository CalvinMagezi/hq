package example.hq.spike.safe

import java.io.File
import java.io.IOException
import java.io.OutputStream
import java.time.LocalDateTime
import java.time.format.DateTimeFormatter
import java.time.format.DateTimeParseException
import java.time.format.ResolverStyle
import org.json.JSONException
import org.json.JSONObject

/** The names `hq` gives its backups, and the one name this app gives a copy that is not finished. */
object BackupNames {
    private const val PREFIX = "hq-backup-"
    private const val EXTENSION = ".hqbak"
    const val PARTIAL = ".partial"
    private val STAMP = DateTimeFormatter.ofPattern("uuuuMMdd'T'HHmmss'Z'").withResolverStyle(ResolverStyle.STRICT)

    /** Exactly what `hq_backup::file_name` makes (`retention.rs`, `is_backup_name`): nothing else in a backup folder is ever listed or deleted. */
    fun isBackupName(name: String): Boolean {
        val stamp = name.removePrefix(PREFIX).removeSuffix(EXTENSION)
        if (!name.startsWith(PREFIX) || !name.endsWith(EXTENSION) || stamp.length != STAMP_LENGTH) return false
        if (!stamp.all { it in '0'..'9' || it == 'T' || it == 'Z' }) return false
        return try {
            LocalDateTime.parse(stamp, STAMP)
            true
        } catch (_: DateTimeParseException) {
            false
        }
    }

    fun partialOf(name: String) = name + PARTIAL

    /** True for `hq-backup-<stamp>.hqbak.partial`: a copy this app began and did not finish. */
    fun isPartial(name: String) = name.endsWith(PARTIAL) && isBackupName(name.removeSuffix(PARTIAL))

    private const val STAMP_LENGTH = 16
}

/** A folder the copies go to. The Android one sits on the system's document tree; tests use a plain directory. */
interface MirrorFolder {
    /** [size] is -1 when the folder does not say. */
    class Item(val name: String, val size: Long)

    /** Throws [IOException] when the folder cannot be read (gone, or the app lost its right to it). */
    fun list(): List<Item>

    fun create(name: String): OutputStream

    /** False when the folder cannot rename: the copy is then not kept, because a half-copied file would carry a real name. */
    fun rename(from: String, to: String): Boolean

    fun delete(name: String): Boolean

    /** Bytes free where the copies go, or null when the folder does not say. */
    fun freeBytes(): Long?
}

enum class MirrorOutcome {
    /** Nothing has been backed up on the phone yet. */
    NothingYet,

    /** The newest backup is already in the folder, whole. */
    UpToDate,
    Copied,

    /** The folder cannot be read: removed, or access taken back. */
    PlaceGone,
    PlaceFull,

    /** The folder took the file but did not keep it whole, or cannot rename. */
    NotWhole,
    Cancelled,
}

/** [name] is the backup looked at, [archiveMs] when it was made on the phone and [removed] how many old copies were deleted from the folder. */
class MirrorResult(val outcome: MirrorOutcome, val name: String? = null, val archiveMs: Long = 0, val removed: Int = 0)

/**
 * Copies the newest backup that `hq` made on the phone into a folder the owner chose. Plain Kotlin and the JDK: the folder is a
 * [MirrorFolder], so the same code runs on a directory in a test and on a document tree on the phone.
 *
 * The file goes in under a name that is not a backup name, is checked, and only then gets its real name. So a copy that is cut
 * short by a kill, a full card or a pulled cable can never pass for a backup, and never pushes a good one out of the kept few.
 */
object MirrorCore {
    /** What the folder must have free beyond the file itself. */
    const val SPACE_MARGIN = 8L * 1024 * 1024
    private const val BUFFER = 64 * 1024
    private const val STATUS = "backup-status.json"

    /** Below this, and not charging, the copy waits: it can be many megabytes written to a card or uploaded by a cloud drive. */
    const val LOW_BATTERY_PERCENT = 15

    fun waitForBattery(percent: Int?, charging: Boolean): Boolean = !charging && percent != null && percent in 0 until LOW_BATTERY_PERCENT

    /** The backups in [local], oldest first. A backup `hq` itself recorded as incomplete is left out: it must not stand in for a good one. */
    fun candidates(local: File): List<File> {
        val bad = incompleteName(local)
        return local.listFiles()?.filter { it.isFile && BackupNames.isBackupName(it.name) && it.name != bad }?.sortedBy { it.name }.orEmpty()
    }

    /** The backup `backup-status.json` calls a failure (one that left files out), if it names one. */
    fun incompleteName(local: File): String? = try {
        val o = JSONObject(File(local, STATUS).readText())
        if (o.optBoolean("ok", true) || o.isNull("path")) null else o.optString("path").substringAfterLast('/').takeIf { it.isNotBlank() }
    } catch (_: IOException) {
        null
    } catch (_: JSONException) {
        null
    }

    /**
     * Brings [folder] up to date with the newest backup in [local]: nothing to do when it is already there, otherwise the copy, a check of
     * its size and the rename, then at most [keep] backups are left in the folder. Never deletes a name that is not a backup name.
     * [cancelled] is asked between chunks.
     */
    fun run(local: File, folder: MirrorFolder, keep: Int, cancelled: () -> Boolean = { false }): MirrorResult {
        val newest = candidates(local).lastOrNull() ?: return MirrorResult(MirrorOutcome.NothingYet)
        val size = newest.length()
        val result = { outcome: MirrorOutcome, removed: Int -> MirrorResult(outcome, newest.name, newest.lastModified(), removed) }
        val listing = try {
            folder.list()
        } catch (_: IOException) {
            return result(MirrorOutcome.PlaceGone, 0)
        }
        // A copy that was cut short by a kill left its partial file behind. Only exact partial names are touched.
        listing.filter { BackupNames.isPartial(it.name) }.forEach { folder.delete(it.name) }
        val have = listing.firstOrNull { it.name == newest.name }
        if (have != null && (have.size == size || have.size < 0)) return result(MirrorOutcome.UpToDate, prune(folder, keep, newest.name))
        // The real name with another size is not a whole copy, whoever made it.
        if (have != null) folder.delete(newest.name)
        val free = folder.freeBytes()
        if (free != null && free < size + SPACE_MARGIN) return result(MirrorOutcome.PlaceFull, 0)
        val partial = BackupNames.partialOf(newest.name)
        try {
            if (!copy(newest, folder, partial, cancelled)) {
                folder.delete(partial)
                return result(MirrorOutcome.Cancelled, 0)
            }
        } catch (e: IOException) {
            folder.delete(partial)
            return result(if (isFull(e)) MirrorOutcome.PlaceFull else MirrorOutcome.PlaceGone, 0)
        }
        // A folder that reports a size must report ours. One that reports none (0 or -1) is trusted, since the write itself did not fail.
        val kept = try {
            folder.list().firstOrNull { it.name == partial }
        } catch (_: IOException) {
            null
        }
        if (kept == null || (kept.size > 0 && kept.size != size) || !folder.rename(partial, newest.name)) {
            folder.delete(partial)
            return result(MirrorOutcome.NotWhole, 0)
        }
        return result(MirrorOutcome.Copied, prune(folder, keep, newest.name))
    }

    /** True when the copy finished; false when it was cancelled. */
    private fun copy(from: File, folder: MirrorFolder, name: String, cancelled: () -> Boolean): Boolean {
        val buffer = ByteArray(BUFFER)
        from.inputStream().use { input ->
            folder.create(name).use { out ->
                while (true) {
                    if (cancelled()) return false
                    val n = input.read(buffer)
                    if (n < 0) break
                    out.write(buffer, 0, n)
                }
                out.flush()
            }
        }
        return true
    }

    /** Deletes the oldest backups beyond [keep]. [protect], the one just written or found, is never deleted. Returns how many went. */
    fun prune(folder: MirrorFolder, keep: Int, protect: String): Int {
        val names = try {
            folder.list().map { it.name }.filter(BackupNames::isBackupName).sorted()
        } catch (_: IOException) {
            return 0
        }
        var removed = 0
        for (name in names.take((names.size - keep.coerceAtLeast(1)).coerceAtLeast(0))) {
            if (name != protect && folder.delete(name)) removed++
        }
        return removed
    }

    private fun isFull(e: Throwable): Boolean = NotesCopy.classify(e) == NotesCopy.Failure.PlaceFull

    /** How long after the last good copy off the phone the owner is told. */
    const val STALE_MS = 7L * 24 * 3_600_000

    /** At most this often. */
    const val REMIND_EVERY_MS = 3L * 24 * 3_600_000

    /**
     * Whether to tell the owner now that nothing recent is off the phone. [offPhoneMs] is the last good copy off it, and [setUpMs] when backups
     * were turned on, which stands in for it until the first copy lands. Nothing is said before backups are on, or within a week of the last copy.
     */
    fun reminderDue(offPhoneMs: Long?, setUpMs: Long?, lastReminderMs: Long?, now: Long): Boolean {
        if (setUpMs == null) return false
        val since = offPhoneMs ?: setUpMs
        if (now - since < STALE_MS) return false
        return lastReminderMs == null || now - lastReminderMs >= REMIND_EVERY_MS
    }
}
