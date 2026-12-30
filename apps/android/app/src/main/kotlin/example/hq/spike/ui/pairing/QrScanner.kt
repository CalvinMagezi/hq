package example.hq.spike.ui.pairing

import android.content.Context
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.util.Size
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.core.resolutionselector.ResolutionSelector
import androidx.camera.core.resolutionselector.ResolutionStrategy
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.compose.LocalLifecycleOwner
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

/**
 * A camera preview that reads QR codes with ZXing. [onText] is called with the text of a code, once per
 * second at most; what to do with it is the caller's business. [onFailed] is called on the main thread when the camera
 * could not be started, so the screen can say so instead of showing a blank square. No frame is stored or sent anywhere.
 * The preview is a square centred in [modifier]'s space: the camera frame is 4:3, so a preview as wide as a tablet
 * would show only a thin strip of it, and a person would hold the code too far away to fit it in.
 */
@Composable
fun QrScanner(modifier: Modifier = Modifier, onFailed: () -> Unit = {}, onText: (String) -> Unit) {
    val context = LocalContext.current
    val owner = LocalLifecycleOwner.current
    val main = remember { Handler(Looper.getMainLooper()) }
    // The decoder runs on its own thread; what it finds is handled on the main thread, where the screen's state lives.
    val analyzer = remember { QrAnalyzer { text -> main.post { onText(text) } } }
    val executor = remember { Executors.newSingleThreadExecutor() }
    val preview = remember { PreviewView(context).apply { scaleType = PreviewView.ScaleType.FILL_CENTER } }
    DisposableEffect(owner) {
        val binding = bind(context, owner, preview, executor, analyzer) { main.post(onFailed) }
        onDispose {
            binding.release()
            executor.shutdown()
            // A frame decoded just before the screen went away must not start a pairing after it.
            main.removeCallbacksAndMessages(null)
        }
    }
    Box(modifier, contentAlignment = Alignment.Center) {
        AndroidView(factory = { preview }, modifier = Modifier.aspectRatio(1f, matchHeightConstraintsFirst = true).clip(RoundedCornerShape(12.dp)))
    }
}

/** A camera binding that can be released before it has finished starting. */
private class Binding {
    @Volatile var disposed = false
    @Volatile var provider: ProcessCameraProvider? = null

    fun release() {
        disposed = true
        provider?.unbindAll()
    }
}

private fun bind(context: Context, owner: LifecycleOwner, preview: PreviewView, executor: ExecutorService, analyzer: QrAnalyzer, onFailed: () -> Unit): Binding {
    val binding = Binding()
    val future = ProcessCameraProvider.getInstance(context)
    future.addListener({
        // Left before the camera was ready, or a phone with no back camera: nothing to bind, and nothing to crash.
        if (binding.disposed) return@addListener
        try {
            val p = future.get()
            binding.provider = p
            val view = Preview.Builder().build().also { it.surfaceProvider = preview.surfaceProvider }
            // Left alone, CameraX hands over about 640x480, too few pixels for a code as dense as a pairing link.
            val frames = ResolutionSelector.Builder()
                .setResolutionStrategy(ResolutionStrategy(Size(QrCode.FRAME_WIDTH, QrCode.FRAME_HEIGHT), ResolutionStrategy.FALLBACK_RULE_CLOSEST_LOWER_THEN_HIGHER))
                .build()
            val analysis = ImageAnalysis.Builder()
                .setResolutionSelector(frames)
                .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
                .build()
                .also { it.setAnalyzer(executor, analyzer) }
            p.unbindAll()
            p.bindToLifecycle(owner, CameraSelector.DEFAULT_BACK_CAMERA, view, analysis)
        } catch (e: Exception) {
            Log.w("HQBRIDGE", "camera not started: ${e.javaClass.simpleName}")
            onFailed()
        }
    }, ContextCompat.getMainExecutor(context))
    return binding
}

/** Decodes the brightness plane of each frame. */
private class QrAnalyzer(private val onText: (String) -> Unit) : ImageAnalysis.Analyzer {
    private val busy = AtomicBoolean(false)
    private var lastAt = 0L
    private var luma = ByteArray(0)
    private var sizeLogged = false

    override fun analyze(image: ImageProxy) {
        image.use {
            if (!sizeLogged) {
                sizeLogged = true
                Log.i("HQBRIDGE", "scanning ${it.width}x${it.height} frames")
            }
            val now = System.currentTimeMillis()
            if (now - lastAt < MIN_GAP_MS || !busy.compareAndSet(false, true)) return
            try {
                val plane = it.planes[0]
                val buffer = plane.buffer
                // The last row may lack its padding; ZXing wants rowStride bytes for every row.
                // Kept between frames: a new array of this size for every frame would keep the collector busy.
                val needed = maxOf(buffer.remaining(), plane.rowStride * it.height)
                if (luma.size < needed) luma = ByteArray(needed)
                buffer.get(luma, 0, buffer.remaining())
                val text = QrCode.decode(luma, plane.rowStride, it.width, it.height)
                if (text != null) {
                    lastAt = now
                    onText(text)
                }
            } finally {
                busy.set(false)
            }
        }
    }

    private companion object {
        const val MIN_GAP_MS = 1_000L
    }
}
