package example.hq.spike.safe

import java.io.File
import java.util.Random
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class BackupSetupTest {
    private val words = listOf("acid", "acorn", "acre", "acts", "afar", "affix", "aged")
    private val dir = "/data/user/0/example.app/files/backups"
    private val key = "/data/user/0/example.app/files/hqhome/backup.key"

    private fun written(existing: String): String = (BackupSetup.withBackupBlock(existing, dir, key) as BackupSetup.Result.Written).text

    @Test fun theWordsComeFromTheCommandsOutputOrNotAtAll() {
        assertEquals(words, BackupSetup.words("acid acorn acre acts afar affix aged\n"))
        assertEquals(words.take(6) + "yo-yo", BackupSetup.words("acid acorn acre acts afar affix yo-yo"))
        assertNull(BackupSetup.words("acid acorn acre"))
        assertNull(BackupSetup.words("acid acorn acre acts afar affix aged extra"))
        assertNull(BackupSetup.words("Error: could not write the key file ok? ok ok"))
        assertNull(BackupSetup.words(""))
    }

    @Test fun theCommandNamesFilesOnlyAndThePhraseIsNeverAnArgument() {
        val command = BackupSetup.command("/lib/libhq.so", "/files/hqhome/backup.key.new")
        assertEquals(listOf("/lib/libhq.so", "backup", "phrase", "--key-out", "/files/hqhome/backup.key.new"), command)
    }

    @Test fun twoDifferentPlacesAreAskedForInOrder() {
        val random = Random(42)
        repeat(500) {
            val (a, b) = BackupSetup.positions(random)
            assertTrue("$a $b", a in 0..6 && b in 0..6 && a < b)
        }
        // Every pair can come up.
        val seen = HashSet<Pair<Int, Int>>()
        repeat(5000) { seen += BackupSetup.positions(random) }
        assertEquals(21, seen.size)
    }

    @Test fun aTypedWordMatchesWhateverTheCaseOrSpacing() {
        assertTrue(BackupSetup.matches(words, 2, " Acre "))
        assertFalse(BackupSetup.matches(words, 2, "acorn"))
        assertFalse(BackupSetup.matches(words, 2, ""))
        assertFalse(BackupSetup.matches(words, 9, "acre"))
    }

    @Test fun theBlockIsAddedToAnEmptyFileAndAfterOtherSettings() {
        assertEquals(File(FIXTURES, "phone-backup-on.yaml").readText().let(::normal), written(""))
        assertEquals("ws_port: 5678\n" + BackupSetup.block(dir, key), written("ws_port: 5678\n"))
        assertEquals("ws_port: 5678\n" + BackupSetup.block(dir, key), written("ws_port: 5678"))
    }

    @Test fun anEarlierBlockIsReplacedAndEverythingAroundItIsKept() {
        val before = "a: 1\nbackup:\n  enabled: false\n  dir: \"/old\"\n  keep: 9\n\nb:\n  c: 2\n"
        assertEquals("a: 1\n" + BackupSetup.block(dir, key) + "\nb:\n  c: 2\n", written(before))
        // At the end of the file, with or without a final newline.
        assertEquals("a: 1\n" + BackupSetup.block(dir, key), written("a: 1\nbackup:\n  enabled: false\n"))
        assertEquals("a: 1\n" + BackupSetup.block(dir, key), written("a: 1\nbackup:\n  enabled: false"))
        // Writing it twice gives the same file.
        assertEquals(written(before), written(written(before)))
        assertEquals(1, Regex("(?m)^backup:").findAll(written(before)).count())
    }

    @Test fun aBackupSectionWrittenAnotherWayIsNeverDuplicated() {
        for (existing in listOf("backup: {enabled: false}\n", "backup:\n  enabled: false\nbackup:\n  keep: 3\n")) {
            assertEquals(existing, BackupSetup.Result.HasOwnBackup, BackupSetup.withBackupBlock(existing, dir, key))
        }
        // A key with a similar name is not it.
        assertTrue(BackupSetup.withBackupBlock("backup_note: 1\n", dir, key) is BackupSetup.Result.Written)
    }

    @Test fun aPathThatCouldBreakTheFileIsRefused() {
        assertEquals(BackupSetup.Result.HasOwnBackup, BackupSetup.withBackupBlock("", "/a\"b", key))
        assertEquals(BackupSetup.Result.HasOwnBackup, BackupSetup.withBackupBlock("", dir, "/a\nb"))
    }

    @Test fun theBlockHoldsPathsAndNumbersAndNoSecret() {
        val text = BackupSetup.block(dir, key)
        assertTrue(text.contains("include_config: false"))
        assertTrue(text.contains("keep: ${BackupSetup.KEEP_ON_PHONE}"))
        assertFalse(words.any { text.contains(it) })
    }

    private fun normal(text: String) = text

    companion object {
        /** Gradle runs unit tests from the app module; the fixtures sit in the Rust crate that reads them. */
        val FIXTURES = File("../../../crates/hq-cli/tests/fixtures/config")
    }
}

/**
 * The Rust test `startup_after_config_writers.rs` starts the real `hq` on these files, and the daemon's backup test makes a backup from the
 * first one. They must stay what the phone really writes. When this fails, copy the writer's new output into the fixture.
 */
class BackupSetupFixturesTest {
    private val dir = "/data/user/0/example.app/files/backups"
    private val key = "/data/user/0/example.app/files/hqhome/backup.key"

    private fun fixture(name: String): String {
        val file = File(BackupSetupTest.FIXTURES, name)
        assertTrue("missing fixture ${file.absolutePath}", file.isFile)
        return file.readText()
    }

    private fun written(existing: String) = (BackupSetup.withBackupBlock(existing, dir, key) as BackupSetup.Result.Written).text

    @Test fun backupsTurnedOnInAnEmptyFile() = assertEquals(fixture("phone-backup-on.yaml"), written(""))

    @Test fun backupsTurnedOnAfterTheFirstRun() = assertEquals(fixture("phone-first-run-other-then-backup.yaml"), written(fixture("phone-first-run-other.yaml")))
}
