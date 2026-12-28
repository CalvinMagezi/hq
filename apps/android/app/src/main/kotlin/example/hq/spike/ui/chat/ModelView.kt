package example.hq.spike.ui.chat

import android.content.Context
import android.opengl.GLES20
import android.opengl.GLSurfaceView
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import example.hq.spike.ui.theme.Mts
import java.nio.ByteBuffer
import java.nio.ByteOrder
import javax.microedition.khronos.egl.EGLConfig
import javax.microedition.khronos.opengles.GL10
import kotlin.math.cos
import kotlin.math.sin

/** Bytes of one corner of the mesh HQ sends: position and normal as floats, then a colour. */
internal const val CORNER_BYTES = 28
private const val NORMAL_AT = 12
private const val COLOUR_AT = 24
private const val START_YAW = -35f
private const val START_PITCH = 25f
private const val STEEPEST = 90f
/** Degrees turned by dragging across the whole view. */
private const val SWEEP = 270f
private const val DEPTH_BITS = 16

// The same light as the web view and the drawn pictures, so a model looks the same on all three.
private const val VERTEX = """
attribute vec3 position;
attribute vec3 normal;
attribute vec4 color;
uniform mat3 turn;
varying vec3 front;
varying vec3 back;
vec3 lit(vec3 n) {
  float key = max(dot(n, vec3(-0.37, 0.56, 0.74)), 0.0);
  vec3 base = color.rgb * (0.45 + 0.48 * key + 0.15 * (0.5 + 0.5 * n.y));
  float shine = max(dot(n, vec3(-0.198, 0.299, 0.933)), 0.0);
  if (color.a > 0.9) return base + 0.10 * key * key;
  if (color.a > 0.5) return base + 0.5 * pow(shine, 30.0);
  float mirrored = 0.2 * max(n.y, 0.0) + 0.6 * pow(shine, 6.0);
  return color.rgb * (0.7 * (0.45 + 0.48 * key + 0.15 * (0.5 + 0.5 * n.y)) + mirrored) + 0.35 * pow(shine, 30.0);
}
void main() {
  vec3 at = turn * position;
  vec3 facing = turn * normal;
  front = lit(facing);
  back = lit(-facing);
  gl_Position = vec4(at.xy * 0.95, -at.z * 0.5, 1.0);
}"""

private const val FRAGMENT = """
precision mediump float;
varying vec3 front;
varying vec3 back;
void main() { gl_FragColor = vec4(gl_FrontFacing ? front : back, 1.0); }"""

/** Column-major turn of [yaw] degrees around the upright axis, then [pitch] towards the viewer. */
internal fun turnMatrix(yaw: Float, pitch: Float): FloatArray {
    val y = Math.toRadians(yaw.toDouble())
    val p = Math.toRadians(pitch.toDouble())
    val (sy, cy, sp, cp) = listOf(sin(y), cos(y), sin(p), cos(p)).map(Double::toFloat)
    return floatArrayOf(cy, sy * sp, -sy * cp, 0f, cp, sp, sy, -cy * sp, cy * cp)
}

/** Draws the triangles on the graphics chip. All calls arrive on the view's GL thread. */
private class ModelRenderer(mesh: ByteArray, private val background: Int, private val onFailed: () -> Unit) : GLSurfaceView.Renderer {
    private val corners = mesh.size / CORNER_BYTES
    private val data: ByteBuffer = ByteBuffer.allocateDirect(mesh.size).order(ByteOrder.nativeOrder()).put(mesh)

    @Volatile var yaw = START_YAW
    @Volatile var pitch = START_PITCH
    private var turn = -1
    private var width = 0
    private var height = 0

    override fun onSurfaceCreated(gl: GL10?, config: EGLConfig?) {
        val program = GLES20.glCreateProgram()
        listOf(GLES20.GL_VERTEX_SHADER to VERTEX, GLES20.GL_FRAGMENT_SHADER to FRAGMENT).forEach { (type, source) ->
            val shader = GLES20.glCreateShader(type)
            GLES20.glShaderSource(shader, source)
            GLES20.glCompileShader(shader)
            GLES20.glAttachShader(program, shader)
        }
        GLES20.glLinkProgram(program)
        val linked = IntArray(1)
        GLES20.glGetProgramiv(program, GLES20.GL_LINK_STATUS, linked, 0)
        if (linked[0] == 0) return onFailed()
        GLES20.glUseProgram(program)
        val buffer = IntArray(1)
        GLES20.glGenBuffers(1, buffer, 0)
        GLES20.glBindBuffer(GLES20.GL_ARRAY_BUFFER, buffer[0])
        data.position(0)
        GLES20.glBufferData(GLES20.GL_ARRAY_BUFFER, data.capacity(), data, GLES20.GL_STATIC_DRAW)
        attribute(program, "position", 3, GLES20.GL_FLOAT, 0)
        attribute(program, "normal", 3, GLES20.GL_FLOAT, NORMAL_AT)
        attribute(program, "color", 4, GLES20.GL_UNSIGNED_BYTE, COLOUR_AT)
        GLES20.glEnable(GLES20.GL_DEPTH_TEST)
        GLES20.glClearColor(android.graphics.Color.red(background) / 255f, android.graphics.Color.green(background) / 255f, android.graphics.Color.blue(background) / 255f, 1f)
        turn = GLES20.glGetUniformLocation(program, "turn")
    }

    private fun attribute(program: Int, name: String, size: Int, type: Int, offset: Int) {
        val at = GLES20.glGetAttribLocation(program, name)
        GLES20.glEnableVertexAttribArray(at)
        GLES20.glVertexAttribPointer(at, size, type, type == GLES20.GL_UNSIGNED_BYTE, CORNER_BYTES, offset)
    }

    override fun onSurfaceChanged(gl: GL10?, width: Int, height: Int) {
        this.width = width
        this.height = height
    }

    override fun onDrawFrame(gl: GL10?) {
        GLES20.glClear(GLES20.GL_COLOR_BUFFER_BIT or GLES20.GL_DEPTH_BUFFER_BIT)
        if (turn < 0) return
        // A square in the middle, so the model keeps its shape on a tall screen.
        val side = minOf(width, height)
        GLES20.glViewport((width - side) / 2, (height - side) / 2, side, side)
        GLES20.glUniformMatrix3fv(turn, 1, false, turnMatrix(yaw, pitch), 0)
        GLES20.glDrawArrays(GLES20.GL_TRIANGLES, 0, corners)
    }
}

private class ModelSurface(context: Context, private val renderer: ModelRenderer) : GLSurfaceView(context) {
    init {
        setEGLContextClientVersion(2)
        setEGLConfigChooser(8, 8, 8, 0, DEPTH_BITS, 0)
        setRenderer(renderer)
        // A frame is drawn only when the view changes, so a model left open costs nothing.
        renderMode = RENDERMODE_WHEN_DIRTY
    }

    fun drag(x: Float, y: Float) {
        val perPixel = SWEEP / minOf(width, height).coerceAtLeast(1)
        renderer.yaw += x * perPixel
        renderer.pitch = (renderer.pitch + y * perPixel).coerceIn(-STEEPEST, STEEPEST)
        requestRender()
    }
}

/** A model the owner turns by dragging. [mesh] is what /api/suite/mesh answered. */
@Composable
internal fun ModelView(mesh: ByteArray, description: String, onFailed: () -> Unit) {
    val background = Mts.Surface000.toArgb()
    var surface by remember(mesh) { mutableStateOf<ModelSurface?>(null) }
    val owner = LocalLifecycleOwner.current
    DisposableEffect(owner, surface) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_RESUME) surface?.onResume()
            if (event == Lifecycle.Event.ON_PAUSE) surface?.onPause()
        }
        owner.lifecycle.addObserver(observer)
        onDispose { owner.lifecycle.removeObserver(observer) }
    }
    AndroidView(
        factory = { context ->
            lateinit var view: ModelSurface
            view = ModelSurface(context, ModelRenderer(mesh, background) { view.post(onFailed) })
            view.also { surface = it }
        },
        modifier = Modifier.fillMaxSize()
            .pointerInput(mesh) {
                detectDragGestures { change, moved ->
                    change.consume()
                    surface?.drag(moved.x, moved.y)
                }
            }
            .semantics { contentDescription = description },
    )
}
