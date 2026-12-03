package example.hq.spike.safe

import java.io.File
import java.io.IOException
import java.io.OutputStream
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

/** A plain directory standing in for the owner's folder, with the ways a real one fails. */
internal class DirFolder(
    val dir: File,
    var free: Long? = null,
    var renameWorks: Boolean = true,
    var gone: Boolean = false,
    var dieAfterBytes: Long = -1,
    var reportedSize: Long? = null,
) : MirrorFolder {
    override fun list(): List<MirrorFolder.Item> {
        if (gone) throw IOException("gone")
        return dir.listFiles().orEmpty().map { MirrorFolder.Item(it.name, reportedSize ?: it.length()) }
    }

    override fun create(name: String): OutputStream {
        val out = File(dir, name).outputStream()
        if (dieAfterBytes < 0) return out
        return object : OutputStream() {
            private var written = 0L
            override fun write(b: Int) {
                if (written >= dieAfterBytes) throw IOException("No space left on device (ENOSPC)")
                out.write(b)
                written++
            }

            override fun write(b: ByteArray, off: Int, len: Int) {
                val room = (dieAfterBytes - written).coerceAtLeast(0).toInt()
                if (len > room) {
                    out.write(b, off, room)
                    out.flush()
                    written += room
                    throw IOException("No space left on device (ENOSPC)")
                }
                out.write(b, off, len)
                written += len
            }

            override fun close() = out.close()
        }
    }

    override fun rename(from: String, to: String): Boolean = renameWorks && File(dir, from).renameTo(File(dir, to))
    override fun delete(name: String): Boolean = File(dir, name).delete()
    override fun freeBytes(): Long? = free
}

class MirrorCoreTest {
    private lateinit var root: File
    private lateinit var local: File
    private lateinit var out: File

    @Before fun setUp() {
        root = java.nio.file.Files.createTempDirectory("mirror").toFile()
        local = File(root, "backups").apply { mkdirs() }
        out = File(root, "card").apply { mkdirs() }
    }

    @After fun tearDown() { root.deleteRecursively() }

    private fun archive(stamp: String, size: Int = 300_000, byte: Int = 7): File = File(local, "hq-backup-$stamp.hqbak").apply { writeBytes(ByteArray(size) { byte.toByte() }) }
    private fun names() = out.list().orEmpty().sorted()

    @Test fun theNewestBackupIsCopiedWholeAndNothingElseIsLeftBehind() {
        archive("20261201T010000Z")
        val newest = archive("20261202T010000Z", byte = 9)
        val r = MirrorCore.run(local, DirFolder(out), keep = 7)
        assertEquals(MirrorOutcome.Copied, r.outcome)
        assertEquals(listOf(newest.name), names())
        assertTrue(File(out, newest.name).readBytes().contentEquals(newest.readBytes()))
    }

    @Test fun aBackupThatIsAlreadyThereIsNotCopiedAgain() {
        val newest = archive("20261202T010000Z")
        assertEquals(MirrorOutcome.Copied, MirrorCore.run(local, DirFolder(out), 7).outcome)
        val stamp = File(out, newest.name).lastModified()
        Thread.sleep(20)
        assertEquals(MirrorOutcome.UpToDate, MirrorCore.run(local, DirFolder(out), 7).outcome)
        assertEquals(stamp, File(out, newest.name).lastModified())
    }

    @Test fun nothingMadeYetIsSaidAsThat() {
        assertEquals(MirrorOutcome.NothingYet, MirrorCore.run(local, DirFolder(out), 7).outcome)
        assertEquals(emptyList<String>(), names())
    }

    @Test fun aCopyCutShortByAKillIsRemovedNextTimeAndNeverPassesForABackup() {
        val newest = archive("20261202T010000Z")
        // What a kill leaves: the unfinished file under its partial name, half written.
        File(out, newest.name + ".partial").writeBytes(ByteArray(1000))
        assertFalse(BackupNames.isBackupName(newest.name + ".partial"))
        assertEquals(MirrorOutcome.Copied, MirrorCore.run(local, DirFolder(out), 7).outcome)
        assertEquals(listOf(newest.name), names())
        assertEquals(newest.length(), File(out, newest.name).length())
    }

    @Test fun aFullCardLeavesNoPartialAndKeepsWhatWasThere() {
        archive("20261201T010000Z").copyTo(File(out, "hq-backup-20261201T010000Z.hqbak"))
        archive("20261202T010000Z")
        val r = MirrorCore.run(local, DirFolder(out, dieAfterBytes = 100_000), 7)
        assertEquals(MirrorOutcome.PlaceFull, r.outcome)
        assertEquals(listOf("hq-backup-20261201T010000Z.hqbak"), names())
    }

    @Test fun aFolderThatReportsTooLittleRoomIsRefusedBeforeAnythingIsWritten() {
        archive("20261202T010000Z", size = 5_000_000)
        assertEquals(MirrorOutcome.PlaceFull, MirrorCore.run(local, DirFolder(out, free = 5_000_100), 7).outcome)
        assertEquals(emptyList<String>(), names())
        assertEquals(MirrorOutcome.Copied, MirrorCore.run(local, DirFolder(out, free = 5_000_000L + MirrorCore.SPACE_MARGIN), 7).outcome)
    }

    @Test fun aFolderThatIsGoneChangesNothing() {
        archive("20261202T010000Z")
        assertEquals(MirrorOutcome.PlaceGone, MirrorCore.run(local, DirFolder(out, gone = true), 7).outcome)
        assertEquals(emptyList<String>(), names())
    }

    @Test fun aFolderThatCannotRenameOrReportsAnotherSizeKeepsNoCopy() {
        archive("20261202T010000Z")
        assertEquals(MirrorOutcome.NotWhole, MirrorCore.run(local, DirFolder(out, renameWorks = false), 7).outcome)
        assertEquals(emptyList<String>(), names())
        assertEquals(MirrorOutcome.NotWhole, MirrorCore.run(local, DirFolder(out, reportedSize = 1234), 7).outcome)
        assertEquals(emptyList<String>(), names())
        // A folder that gives no size is trusted, since the write itself did not fail.
        assertEquals(MirrorOutcome.Copied, MirrorCore.run(local, DirFolder(out, reportedSize = -1), 7).outcome)
    }

    @Test fun aSameNamedFileOfAnotherSizeIsNotAWholeCopyAndIsReplaced() {
        val newest = archive("20261202T010000Z")
        File(out, newest.name).writeBytes(ByteArray(10))
        assertEquals(MirrorOutcome.Copied, MirrorCore.run(local, DirFolder(out), 7).outcome)
        assertEquals(newest.length(), File(out, newest.name).length())
    }

    @Test fun onlyTheNewestSevenBackupsStayAndNothingWithAnotherNameIsTouched() {
        for (day in 1..8) File(out, "hq-backup-2026110${day}T010000Z.hqbak").writeBytes(ByteArray(3))
        File(out, "notes.txt").writeText("mine")
        File(out, "hq-backup-notes.md").writeText("mine too")
        File(out, "hq-backup-20261101T010000Z.hqbak.sig").writeText("not a backup")
        archive("20261202T010000Z")
        val r = MirrorCore.run(local, DirFolder(out), keep = 7)
        assertEquals(MirrorOutcome.Copied, r.outcome)
        assertEquals(2, r.removed)
        val left = names()
        assertEquals(7, left.count(BackupNames::isBackupName))
        assertTrue(left.containsAll(listOf("notes.txt", "hq-backup-notes.md", "hq-backup-20261101T010000Z.hqbak.sig", "hq-backup-20261202T010000Z.hqbak")))
        assertFalse(left.contains("hq-backup-20261101T010000Z.hqbak"))
    }

    @Test fun aBackupHqCalledIncompleteDoesNotStandInForAGoodOne() {
        val good = archive("20261201T010000Z", byte = 1)
        val bad = archive("20261202T010000Z", byte = 2)
        File(local, "backup-status.json").writeText("""{"ok":false,"message":"x","path":"/data/files/backups/${bad.name}","files":3,"left_out":1}""")
        assertEquals(bad.name, MirrorCore.incompleteName(local))
        assertEquals(listOf(good), MirrorCore.candidates(local))
        assertEquals(MirrorOutcome.Copied, MirrorCore.run(local, DirFolder(out), 7).outcome)
        assertEquals(listOf(good.name), names())
        // A failure that made no file names none.
        File(local, "backup-status.json").writeText("""{"ok":false,"message":"no room","path":null,"files":0,"left_out":0}""")
        assertNull(MirrorCore.incompleteName(local))
        File(local, "backup-status.json").writeText("""{"ok":true,"message":"fine","path":"/x/${bad.name}","files":3,"left_out":0}""")
        assertNull(MirrorCore.incompleteName(local))
    }

    @Test fun cancellingStopsTheCopyAndRemovesItsFile() {
        archive("20261202T010000Z", size = 1_000_000)
        var chunks = 0
        val r = MirrorCore.run(local, DirFolder(out), 7) { ++chunks > 3 }
        assertEquals(MirrorOutcome.Cancelled, r.outcome)
        assertEquals(emptyList<String>(), names())
    }

    @Test fun backupNamesAreExactlyWhatHqMakes() {
        assertTrue(BackupNames.isBackupName("hq-backup-20260102T030405Z.hqbak"))
        assertTrue(BackupNames.isBackupName("hq-backup-20261130T235959Z.hqbak"))
        for (bad in listOf(
            "hq-backup-20260102T030405Z.hqbak.partial", "hq-backup-20260102T030405Z.hqbak.sig", "hq-backup-2026010T030405Z.hqbak",
            "hq-backup-20261301T030405Z.hqbak", "hq-backup-20260102T0304056.hqbak", "hq-backup-abcdefghTijklmnZ.hqbak",
            "backup-20260102T030405Z.hqbak", "hq-backup-20260102T030405Z", "",
        )) assertFalse(bad, BackupNames.isBackupName(bad))
        assertTrue(BackupNames.isPartial("hq-backup-20260102T030405Z.hqbak.partial"))
        assertFalse(BackupNames.isPartial("hq-backup-notes.md.partial"))
    }

    @Test fun theCopyWaitsOnlyForALowBatteryThatIsNotCharging() {
        assertTrue(MirrorCore.waitForBattery(14, charging = false))
        assertFalse(MirrorCore.waitForBattery(15, charging = false))
        assertFalse(MirrorCore.waitForBattery(3, charging = true))
        assertFalse(MirrorCore.waitForBattery(null, charging = false))
    }

    @Test fun theOwnerIsRemindedAfterAWeekAndThenOnlyEveryThreeDays() {
        val day = 24L * 3_600_000
        val now = 100 * day
        // Backups not turned on: nothing is said.
        assertFalse(MirrorCore.reminderDue(null, null, null, now))
        // Turned on three days ago, nothing off the phone yet: too soon.
        assertFalse(MirrorCore.reminderDue(null, now - 3 * day, null, now))
        // A week with nothing off the phone.
        assertTrue(MirrorCore.reminderDue(null, now - 8 * day, null, now))
        // A copy from yesterday settles it, however long ago backups were turned on.
        assertFalse(MirrorCore.reminderDue(now - day, now - 90 * day, null, now))
        // A copy from eight days ago is stale.
        assertTrue(MirrorCore.reminderDue(now - 8 * day, now - 90 * day, null, now))
        // Told yesterday: not again until the third day.
        assertFalse(MirrorCore.reminderDue(now - 8 * day, now - 90 * day, now - day, now))
        assertTrue(MirrorCore.reminderDue(now - 8 * day, now - 90 * day, now - 3 * day, now))
    }

    @Test fun theChosenFolderIsKeptAcrossARestartAndAProblemIsOnlyReportedForRealFailures() {
        val files = File(root, "files").apply { mkdirs() }
        assertNull(MirrorState.read(files))
        MirrorState.write(files, MirrorState("content://tree/x", "Card", onPhone = false))
        val read = MirrorState.read(files)!!
        assertEquals("Card", read.name)
        assertNull(read.problem)
        assertEquals(MirrorOutcome.PlaceFull, read.with(MirrorOutcome.PlaceFull).problem)
        MirrorState.write(files, read.with(MirrorOutcome.PlaceGone))
        assertEquals(MirrorOutcome.PlaceGone, MirrorState.read(files)!!.problem)
        assertNull(read.with(MirrorOutcome.Copied).problem)
        assertNull(read.with(MirrorOutcome.UpToDate).problem)
        assertNull(MirrorState.parse("not json"))
        assertNull(MirrorState.parse("""{"name":"no tree"}"""))
        MirrorState.clear(files)
        assertNull(MirrorState.read(files))
        assertNotNull(MirrorState.parse(read.toJson()))
    }
}
