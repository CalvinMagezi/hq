package example.hq.spike.scribe

import android.content.Context
import android.media.AudioFormat
import android.media.MediaCodec
import android.media.MediaExtractor
import android.media.MediaFormat
import android.net.Uri
import java.nio.ByteOrder

/** The recording could not be read: no sound in it, or a kind this phone has no decoder for. */
class UnreadableAudio(message: String, cause: Throwable? = null) : Exception(message, cause)

/** The recording is longer than what the share sheet writes out. */
class TooLongAudio : Exception("the recording is too long")

/**
 * Reads a shared recording with Android's own decoders (Opus, AAC, MP3, WAV and the rest it has) and hands over 16 kHz mono sound
 * as it is decoded, so a long one is never held whole in memory. Blocking; call it off the main thread.
 */
object AudioDecoder {
    const val MAX_SECONDS = 30 * 60
    private const val WAIT_US = 10_000L

    /** [progress] hears how far through the recording it is, 0 to 1, when the recording says how long it is. */
    fun decode(context: Context, uri: Uri, progress: (Float) -> Unit, sink: (FloatArray) -> Unit) {
        val extractor = MediaExtractor()
        var codec: MediaCodec? = null
        try {
            extractor.setDataSource(context, uri, null)
            val track = (0 until extractor.trackCount).firstOrNull { extractor.getTrackFormat(it).getString(MediaFormat.KEY_MIME)?.startsWith("audio/") == true }
                ?: throw UnreadableAudio("no sound in this file")
            val format = extractor.getTrackFormat(track)
            val length = if (format.containsKey(MediaFormat.KEY_DURATION)) format.getLong(MediaFormat.KEY_DURATION) else 0L
            if (length > MAX_SECONDS * 1_000_000L) throw TooLongAudio()
            extractor.selectTrack(track)
            codec = MediaCodec.createDecoderByType(format.getString(MediaFormat.KEY_MIME)!!)
            codec.configure(format, null, null, 0)
            codec.start()
            pump(extractor, codec, length, progress, sink)
        } catch (e: UnreadableAudio) {
            throw e
        } catch (e: TooLongAudio) {
            throw e
        } catch (e: Exception) {
            // The extractor and the codec fail in many undocumented ways on a damaged file.
            if (e is InterruptedException || e is java.util.concurrent.CancellationException) throw e
            throw UnreadableAudio("could not decode this recording", e)
        } finally {
            runCatching { codec?.stop() }
            codec?.release()
            extractor.release()
        }
    }

    private fun pump(extractor: MediaExtractor, codec: MediaCodec, length: Long, progress: (Float) -> Unit, sink: (FloatArray) -> Unit) {
        val info = MediaCodec.BufferInfo()
        var to16k: To16k? = null
        var float = false
        var fed = false
        var samples = 0L
        var quiet = 0
        while (true) {
            if (!fed) {
                val slot = codec.dequeueInputBuffer(WAIT_US)
                if (slot >= 0) {
                    val size = extractor.readSampleData(codec.getInputBuffer(slot)!!, 0)
                    if (size < 0) {
                        codec.queueInputBuffer(slot, 0, 0, 0, MediaCodec.BUFFER_FLAG_END_OF_STREAM)
                        fed = true
                    } else {
                        codec.queueInputBuffer(slot, 0, size, extractor.sampleTime, 0)
                        extractor.advance()
                    }
                }
            }
            val slot = codec.dequeueOutputBuffer(info, WAIT_US)
            if (slot == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                val out = codec.outputFormat
                float = out.containsKey(MediaFormat.KEY_PCM_ENCODING) && out.getInteger(MediaFormat.KEY_PCM_ENCODING) == AudioFormat.ENCODING_PCM_FLOAT
                to16k = To16k(out.getInteger(MediaFormat.KEY_SAMPLE_RATE), out.getInteger(MediaFormat.KEY_CHANNEL_COUNT))
            } else if (slot >= 0) {
                quiet = 0
                if (info.size > 0) {
                    val buffer = codec.getOutputBuffer(slot)!!.order(ByteOrder.nativeOrder())
                    buffer.position(info.offset)
                    buffer.limit(info.offset + info.size)
                    val pcm = if (float) {
                        buffer.asFloatBuffer().let { b -> FloatArray(b.remaining()).also { b.get(it) } }
                    } else {
                        buffer.asShortBuffer().let { b -> FloatArray(b.remaining()) { b.get() / 32768f } }
                    }
                    val sound = (to16k ?: throw UnreadableAudio("the decoder did not say what it decodes")).push(pcm)
                    if (sound.isNotEmpty()) {
                        samples += sound.size
                        if (samples > MAX_SECONDS * 16_000L) throw TooLongAudio()
                        sink(sound)
                    }
                }
                codec.releaseOutputBuffer(slot, false)
                if (length > 0) progress((info.presentationTimeUs.toFloat() / length).coerceIn(0f, 1f))
                if (info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) break
            } else if (fed && ++quiet > STUCK) {
                throw UnreadableAudio("the decoder stopped answering")
            }
        }
        to16k?.finish()?.takeIf { it.isNotEmpty() }?.let(sink)
    }

    /** Ten seconds of nothing after the last input went in. */
    private const val STUCK = 1_000
}
