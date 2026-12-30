package example.hq.spike.talk

import android.content.Context
import androidx.test.core.app.ApplicationProvider
import example.hq.spike.download.Downloads
import java.io.File
import java.util.Collections
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import org.apache.commons.compress.archivers.tar.TarArchiveEntry
import org.apache.commons.compress.archivers.tar.TarArchiveOutputStream
import org.apache.commons.compress.compressors.bzip2.BZip2CompressorOutputStream
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** The job that puts the talk's parts in place, over small archives shaped like the real one. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class TalkPlacingTest {
    private val context = ApplicationProvider.getApplicationContext<Context>()
    private val parts = TalkParts(context)
    private val files = listOf(TalkParts.DURATION, TalkParts.TEXT, TalkParts.VECTOR, TalkParts.VOCODER, TalkParts.SETTINGS, TalkParts.INDEXER, TalkParts.STYLE, TalkParts.LICENSE)
    private val archive = File(Downloads.dirOf(context), "talk-voice.tar.bz2")
    private val detector = File(Downloads.dirOf(context), "silero_vad.onnx")

    @Before fun clean() = parts.delete()

    @After fun tidy() = parts.delete()

    /** Noise, so the archive is read in many pieces as the real one is. */
    private fun pack(names: List<String> = files, each: Int = 200_000) {
        archive.parentFile?.mkdirs()
        val noise = java.util.Random(7)
        TarArchiveOutputStream(BZip2CompressorOutputStream(archive.outputStream().buffered())).use { tar ->
            for (name in names) {
                val body = ByteArray(each).also(noise::nextBytes)
                tar.putArchiveEntry(TarArchiveEntry("sherpa-onnx-supertonic-3-tts-int8-2026-05-11/$name").apply { size = body.size.toLong() })
                tar.write(body)
                tar.closeArchiveEntry()
            }
        }
    }

    private fun missing() = parts.missing().map { it.id }

    @Test fun whatArrivedIsPutInPlaceAndTheScreenHearsHowFarItIs() = runBlocking {
        pack()
        detector.writeText("a small model")
        assertTrue(parts.packed())
        val seen = Collections.synchronizedList(ArrayList<TalkPlacing.State>())
        val watching = CountDownLatch(1)
        val watcher = CoroutineScope(Dispatchers.Default)
        watcher.launch { TalkPlacing.state.collect { seen += it; watching.countDown() } }
        assertTrue(watching.await(5, TimeUnit.SECONDS))
        TalkPlacing.run(context)
        watcher.cancel()
        assertEquals(TalkPlacing.State.Idle, TalkPlacing.state.value)
        assertTrue("$seen", seen.any { it is TalkPlacing.State.On })
        assertFalse(TalkParts.VOICE_ID in missing())
        assertFalse(TalkParts.DETECTOR_ID in missing())
        assertFalse(archive.exists())
        assertTrue(files.all { File(parts.voice, it).length() == 200_000L })
    }

    @Test fun theShareGoesUpToTheWholeArchive() {
        pack()
        val shares = ArrayList<Float>()
        assertTrue(parts.finish { shares += it })
        assertEquals(shares.sorted(), shares)
        assertTrue("${shares.size}", shares.size > 10)
        assertEquals(1f, shares.last(), 0.001f)
    }

    @Test fun anArchiveThatDoesNotOpenIsKeptAndSaidAndASecondGoWorks() = runBlocking {
        pack(files.dropLast(1))
        TalkPlacing.run(context)
        assertEquals(TalkPlacing.State.Failed, TalkPlacing.state.value)
        assertTrue(TalkParts.VOICE_ID in missing())
        assertTrue("the download is not thrown away", archive.isFile)
        pack()
        TalkPlacing.run(context)
        assertEquals(TalkPlacing.State.Idle, TalkPlacing.state.value)
        assertFalse(TalkParts.VOICE_ID in missing())
    }

    @Test fun twoScreensWaitOnOneJob() = runBlocking {
        pack(each = 1_000_000)
        val first = TalkPlacing.start(context)
        assertSame(first, TalkPlacing.start(context))
        first.join()
        assertFalse(TalkParts.VOICE_ID in missing())
    }

    @Test fun whatIsStillToFetchIsKnownWhileTheVoiceUnpacks() {
        pack()
        var during: List<String>? = null
        parts.finish { if (during == null) during = missing() }
        // Asked from the unpacking itself: the answer never waits for it.
        assertEquals(true, during?.contains(TalkParts.VOICE_ID))
    }
}
