package example.hq.spike.ui.firstrun

import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/** An interrupted restore leaves `.hq-restore-<12 hex>` beside the target; only that exact form is swept. */
class RestoreLeftoversTest {
    @get:Rule val tmp = TemporaryFolder()

    @Test fun aMatchIsRemovedWithItsContents() {
        val left = File(tmp.root, ".hq-restore-0123456789ab").also { File(it, "Notes").mkdirs() }
        File(left, "Notes/a.md").writeText("plain")
        assertEquals(1, RestoreLogic.sweepLeftovers(tmp.root))
        assertFalse(left.exists())
    }

    @Test fun lookAlikesAndFilesAreKept() {
        val keep = listOf(".hq-restore-0123456789a", ".hq-restore-0123456789abc", ".hq-restore-0123456789zz", ".hq-restore-0123456789AB", ".hq-restore-", "hq-restore-0123456789ab", ".vault", ".vault-restoring")
            .map { File(tmp.root, it).also { f -> f.mkdirs() } }
        val file = File(tmp.root, ".hq-restore-aaaaaaaaaaaa").also { it.writeText("x") }
        assertEquals(0, RestoreLogic.sweepLeftovers(tmp.root))
        keep.forEach { assertTrue(it.exists()) }
        assertTrue(file.exists())
    }

    @Test fun aSymlinkIsNotFollowed() {
        val target = tmp.newFolder("outside").also { File(it, "keep.txt").writeText("mine") }
        val link = File(tmp.root, ".hq-restore-0123456789ab")
        Files.createSymbolicLink(link.toPath(), target.toPath())
        val left = File(tmp.root, ".hq-restore-ba9876543210").also { it.mkdirs() }
        Files.createSymbolicLink(File(left, "inner").toPath(), target.toPath())
        assertEquals(1, RestoreLogic.sweepLeftovers(tmp.root))
        assertTrue(Files.isSymbolicLink(link.toPath()))
        assertFalse(left.exists())
        assertEquals("mine", File(target, "keep.txt").readText())
    }
}
