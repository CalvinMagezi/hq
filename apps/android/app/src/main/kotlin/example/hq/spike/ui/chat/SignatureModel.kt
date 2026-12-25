package example.hq.spike.ui.chat

import org.json.JSONArray
import org.json.JSONObject
import kotlin.math.roundToInt

/** A point on the signature pad, in the pad's own units. */
data class PadPoint(val x: Float, val y: Float)

/** The signature HQ has saved, as `GET /api/signature` describes it. */
sealed interface SavedSignature {
    data class Strokes(val strokes: List<List<PadPoint>>) : SavedSignature
    /** A cleaned photo of a signature on paper, as PNG bytes in base64. */
    data class Picture(val png: String) : SavedSignature
}

/** The signature pad's rules (`/api/signature`, docs/PDF_FORMS.md). The web pad keeps the same units. */
object SignaturePad {
    /** The card id in `meta.settings_cards`. */
    const val CARD = "signature"
    const val PATH = "/api/signature"
    const val PHOTO_PATH = "/api/signature/photo"
    const val WIDTH = 600f
    const val HEIGHT = 200f
    const val MAX_PHOTO_BYTES = 15 * 1024 * 1024

    private fun tenth(v: Float, size: Float) = (v.coerceIn(0f, size) * 10).roundToInt() / 10f

    /** Where a touch at [x], [y] on a pad drawn [wide] by [high] lands, never outside it. */
    fun point(x: Float, y: Float, wide: Int, high: Int): PadPoint =
        PadPoint(tenth(x / wide.coerceAtLeast(1) * WIDTH, WIDTH), tenth(y / high.coerceAtLeast(1) * HEIGHT, HEIGHT))

    fun body(strokes: List<List<PadPoint>>): JSONObject {
        val lines = JSONArray()
        strokes.forEach { stroke ->
            val line = JSONArray()
            stroke.forEach { line.put(JSONArray().put(it.x.toDouble()).put(it.y.toDouble())) }
            lines.put(line)
        }
        return JSONObject().put("kind", "strokes").put("width", WIDTH.toInt()).put("height", HEIGHT.toInt()).put("strokes", lines)
    }

    /** What HQ answered, or null when nothing readable is saved. */
    fun parse(o: JSONObject): SavedSignature? {
        val s = o.optJSONObject("signature") ?: return null
        return when (s.optString("kind")) {
            "image" -> s.optString("png").takeIf { it.isNotBlank() }?.let { SavedSignature.Picture(it) }
            "strokes" -> {
                val lines = s.optJSONArray("strokes") ?: return null
                val strokes = (0 until lines.length()).mapNotNull { i ->
                    val line = lines.optJSONArray(i) ?: return@mapNotNull null
                    (0 until line.length()).mapNotNull { j ->
                        val p = line.optJSONArray(j)
                        val x = p?.optDouble(0, Double.NaN) ?: Double.NaN
                        val y = p?.optDouble(1, Double.NaN) ?: Double.NaN
                        if (x.isFinite() && y.isFinite()) PadPoint(x.toFloat(), y.toFloat()) else null
                    }.takeIf { it.isNotEmpty() }
                }
                strokes.takeIf { it.isNotEmpty() }?.let { SavedSignature.Strokes(it) }
            }
            else -> null
        }
    }

    /** The box around the ink as left, top, width and height, with a little room. */
    fun inkBox(strokes: List<List<PadPoint>>): FloatArray {
        val points = strokes.flatten()
        if (points.isEmpty()) return floatArrayOf(0f, 0f, WIDTH, HEIGHT)
        val left = points.minOf { it.x } - 8f
        val top = points.minOf { it.y } - 8f
        return floatArrayOf(left, top, points.maxOf { it.x } - left + 8f, points.maxOf { it.y } - top + 8f)
    }
}
