package example.hq.spike.scribe

import java.io.File
import java.util.zip.GZIPOutputStream
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/** A shell script stands in for `hq-scribe`: the same pipes and the same lines. */
class ScribeTest {
    @get:Rule val folder = TemporaryFolder()

    private fun program(script: String) = Scribe(listOf("/bin/sh", "-c", script))

    private fun sound(samples: Int = 16_000): ((FloatArray) -> Unit) -> Unit = { sink -> sink(FloatArray(samples)) }

    @Test fun `every sample arrives and the pieces come back as one text`() = runBlocking {
        val got = folder.newFile("got")
        val script = """cat > '${got.path}'
            echo '{"type":"text","text":"Call me tomorrow.","at":2}'
            echo 'a warning on the error stream'
            printf '%s\n' '{"type":"text","text":"\n\nAnd bring the receipt.","at":4}'
            echo '{"type":"text","text":"Thanks.","at":5}'
            echo '{"type":"done","seconds":5}'"""
        val words = program(script).write(sound(48_000))
        assertEquals("Call me tomorrow.\n\nAnd bring the receipt. Thanks.", words)
        assertEquals(48_000L * 4, got.length())
    }

    @Test fun `silence is an empty answer`() = runBlocking {
        assertEquals("", program("cat >/dev/null; echo '{\"type\":\"done\",\"seconds\":1}'").write(sound()))
    }

    @Test fun `what the program says went wrong is passed on`() {
        val e = assertThrows(ScribeFailed::class.java) {
            runBlocking { program("echo '{\"type\":\"error\",\"message\":\"model file: cannot open\"}'; exit 1").write(sound(1_000_000)) }
        }
        assertEquals("model file: cannot open", e.message)
    }

    @Test fun `a program that dies part way is a failure, not a short text`() {
        assertThrows(ScribeFailed::class.java) {
            runBlocking { program("echo '{\"type\":\"text\",\"text\":\"Half of\"}'; exit 9").write(sound()) }
        }
    }

    @Test fun `a recording that cannot be read says so`() {
        assertThrows(UnreadableAudio::class.java) {
            runBlocking { program("cat >/dev/null").write { throw UnreadableAudio("damaged") } }
        }
    }

    @Test fun `closing the sheet stops the program`() = runBlocking {
        val beat = File(folder.root, "beat")
        val job = launch(Dispatchers.Default) { program("while true; do echo x >> '${beat.path}'; sleep 0.05; done").write(sound(10)) }
        withTimeout(5_000) { while (!beat.exists()) kotlinx.coroutines.delay(10) }
        job.cancel()
        withTimeout(5_000) { job.join() }
        kotlinx.coroutines.delay(200)
        val before = beat.length()
        kotlinx.coroutines.delay(300)
        assertEquals(before, beat.length())
    }

    @Test fun `a fetched model is unpacked whole or not at all`() {
        val packed = folder.newFile("model.gz")
        GZIPOutputStream(packed.outputStream()).use { it.write(ByteArray(10_000) { i -> i.toByte() }) }
        val target = File(folder.root, "in/model.tzf")
        assertTrue(ScribeParts.unpack(packed, target))
        assertEquals(10_000L, target.length())
        assertFalse(packed.exists())

        val broken = folder.newFile("broken.gz").apply { writeText("not an archive") }
        val other = File(folder.root, "in/other.tzf")
        assertFalse(ScribeParts.unpack(broken, other))
        assertFalse(other.exists())
        assertFalse(File(other.path + ".part").exists())
    }
}
