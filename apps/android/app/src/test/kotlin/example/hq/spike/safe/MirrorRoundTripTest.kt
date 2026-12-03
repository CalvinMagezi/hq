package example.hq.spike.safe

import java.io.File
import java.nio.file.Files
import java.nio.file.attribute.PosixFilePermissions
import java.util.concurrent.TimeUnit
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeNotNull
import org.junit.Before
import org.junit.Test

/**
 * The whole phone path with the real `hq` binary: the app's own command makes the words, its own config block turns backups on, a backup
 * is made and sealed with the key the words made, [MirrorCore] copies it into another folder, and `hq restore` opens the copy with the
 * words and nothing else, as a new phone would. A wrong word and a cut-short copy are refused.
 *
 * It needs a Linux or macOS `hq` and python3 (for an empty database), so it is skipped unless `HQ_BIN` names the binary:
 * `HQ_BIN=$PWD/target/debug/hq ./gradlew :app:testDebugUnitTest --tests '*MirrorRoundTripTest'`.
 * The `hq` side of the same path, from the daemon task, is `what_the_phone_writes_makes_a_backup_the_words_restore_from_the_copy` in the Rust tests.
 */
class MirrorRoundTripTest {
    private val hq: String? = System.getenv("HQ_BIN")?.takeIf { File(it).isFile }
    private lateinit var root: File

    @Before fun setUp() {
        assumeNotNull(hq)
        root = Files.createTempDirectory("roundtrip").toFile()
    }

    @After fun tearDown() { if (::root.isInitialized) root.deleteRecursively() }

    private class Ran(val exit: Int, val out: String, val err: String)

    private fun run(vararg args: String, extra: Map<String, String> = emptyMap()): Ran {
        val files = File(root, "files")
        val pb = ProcessBuilder(*args)
        pb.environment().apply {
            clear()
            put("HOME", files.path)
            put("TMPDIR", files.path)
            put("HQ_PROFILE", "mobile")
            put("HQ_CONFIG_PATH", File(files, "hqhome/config.yaml").path)
            putAll(extra)
        }
        val err = File(root, "err.txt")
        val child = pb.redirectError(err).start()
        child.outputStream.close()
        val out = child.inputStream.bufferedReader().readText()
        assertTrue("took too long: ${args.toList()}", child.waitFor(120, TimeUnit.SECONDS))
        return Ran(child.exitValue(), out, err.readText())
    }

    private fun private(file: File, text: String) {
        file.writeText(text)
        Files.setPosixFilePermissions(file.toPath(), PosixFilePermissions.fromString("rw-------"))
    }

    @Test fun theWordsAndTheCopyAloneBringTheVaultBack() {
        val files = File(root, "files").apply { mkdirs() }
        val home = File(files, "hqhome").apply { mkdirs() }
        val vault = File(home, ".vault")
        File(vault, "Notebooks").mkdirs()
        File(vault, "Notebooks/plan.md").apply { writeText("# Plan\n\nBuy a goat.\n"); setLastModified(System.currentTimeMillis() - 60_000) }
        File(vault, "_data").mkdirs()
        val py = ProcessBuilder("python3", "-c", "import sqlite3,sys;c=sqlite3.connect(sys.argv[1]);c.execute('create table t(a)');c.commit()", File(vault, "_data/vault.db").path).start()
        assumeNotNull(py.takeIf { it.waitFor(30, TimeUnit.SECONDS) && it.exitValue() == 0 })

        // 1. What Turn on backups does: the words, then the key, then the block.
        val keyNew = File(files, BackupSetup.NEW_KEY_FILE)
        val made = run(*BackupSetup.command(hq!!, keyNew.path).toTypedArray())
        assertEquals(made.err, 0, made.exit)
        val words = BackupSetup.words(made.out)
        assertNotNull("seven words on stdout: ${made.out}", words)
        val key = File(files, BackupSetup.KEY_FILE)
        assertTrue(keyNew.renameTo(key))
        val config = (BackupSetup.withBackupBlock("", File(files, BackupSetup.DIR).path, key.path) as BackupSetup.Result.Written).text
        File(home, "config.yaml").writeText(config)

        // 2. A backup, as the daily task makes it (its own test is in Rust), then the copy to another folder.
        val env = mapOf("HQ_VAULT_PATH" to vault.path)
        val local = File(files, BackupSetup.DIR)
        val created = run(hq, "backup", "create", "--out", local.path, "--key-file", key.path, extra = env)
        assertEquals(created.err + created.out, 0, created.exit)
        val card = File(root, "card").apply { mkdirs() }
        val result = MirrorCore.run(local, DirFolder(card), BackupSetup.KEEP_ON_PHONE)
        assertEquals(MirrorOutcome.Copied, result.outcome)
        val copy = File(card, result.name!!)
        assertTrue(copy.isFile && copy.length() == File(local, result.name!!).length())
        assertEquals(listOf(result.name!!), card.list().orEmpty().toList())

        // 3. A new phone has the copy and the words. The words file is what the app writes: one line, private.
        val wordsFile = File(root, "words").also { private(it, words!!.joinToString(" ") + "\n") }
        val into = File(root, "new-phone")
        val restored = run(hq, "restore", copy.path, "--into", into.path, "--phrase-file", wordsFile.path, "--no-reindex", extra = env)
        assertEquals(restored.err + restored.out, 0, restored.exit)
        assertEquals("# Plan\n\nBuy a goat.\n", File(into, "Notebooks/plan.md").readText())
        assertTrue("the key must never be inside a backup", !File(into, "backup.key").exists() && !File(into, "hqhome").exists())

        // 4. One wrong word, and nothing is restored: exit 3 is what the app turns into "these words do not open this backup".
        val wrong = words!!.toMutableList().also { it[3] = if (it[3] == "acid") "acorn" else "acid" }
        val wrongFile = File(root, "wrong").also { private(it, wrong.joinToString(" ") + "\n") }
        val denied = run(hq, "restore", copy.path, "--into", File(root, "denied").path, "--phrase-file", wrongFile.path, "--no-reindex", extra = env)
        assertEquals(3, denied.exit)
        assertTrue(!File(root, "denied").exists())

        // 5. A copy cut short is refused, never restored half way.
        val cut = File(root, "cut.hqbak").also { f -> copy.inputStream().use { i -> f.outputStream().use { o -> o.write(i.readNBytes((copy.length() / 2).toInt())) } } }
        val broken = run(hq, "restore", cut.path, "--into", File(root, "broken").path, "--phrase-file", wordsFile.path, "--no-reindex", extra = env)
        assertTrue(broken.exit != 0)
        assertTrue(!File(root, "broken").exists())
    }
}
