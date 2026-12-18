package online.agenthq.home

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.graphics.PorterDuff
import android.graphics.PorterDuffXfermode
import android.graphics.Rect
import android.graphics.RectF
import android.graphics.drawable.AdaptiveIconDrawable
import android.graphics.drawable.Drawable
import android.os.Build
import android.util.LruCache
import androidx.compose.ui.graphics.toArgb
import androidx.core.graphics.createBitmap
import androidx.core.graphics.drawable.toBitmap
import kotlin.math.roundToInt

private const val CACHE_BYTES = 8 * 1024 * 1024
private const val SQUIRCLE_HANDLE = 0.92f
private const val LEGACY_ICON_FRACTION = 0.75f

internal class IconRenderer(private val style: IconStyle, private val pixels: Int, private val dpi: Int) {
    // Activity aliases can supply distinct icons inside the same package.
    private data class Key(val packageName: String, val style: IconStyle, val activity: String)

    private val cache = object : LruCache<Key, Bitmap>(CACHE_BYTES) {
        override fun sizeOf(key: Key, value: Bitmap): Int = value.allocationByteCount
    }
    private val bounds = RectF(0f, 0f, pixels.toFloat(), pixels.toFloat())
    private val shape = squircle(pixels.toFloat())
    private val panel = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Tokens.Panel.toArgb() }
    private val mask = Paint().apply { xfermode = PorterDuffXfermode(PorterDuff.Mode.SRC_IN) }

    fun bitmapFor(app: LaunchableApp): Bitmap? {
        val key = Key(app.packageName, style, app.info.componentName.className)
        cache.get(key)?.let { return it }
        val bitmap = runCatching { render(app) }.getOrNull() ?: return null
        cache.put(key, bitmap)
        return bitmap
    }

    private fun render(app: LaunchableApp): Bitmap {
        if (style == IconStyle.System) return app.info.getBadgedIcon(dpi).toBitmap(pixels, pixels)

        val icon = app.info.getIcon(dpi).mutate()
        val adaptive = icon as? AdaptiveIconDrawable
        val monochrome = monochromeFor(adaptive)
        val tile = tileFor(style, monochrome != null, Build.VERSION.SDK_INT)
        val bitmap = createBitmap(pixels, pixels)
        val canvas = Canvas(bitmap)
        canvas.drawPath(shape, panel)
        // Compositing into the filled path keeps the mask edges antialiased.
        val layer = canvas.saveLayer(bounds, mask)
        canvas.drawRect(bounds, panel)
        when {
            tile == IconStyle.Themed && monochrome != null -> {
                monochrome.setTint(Tokens.BrandBlue.toArgb())
                monochrome.drawIn(canvas, adaptiveLayerBounds())
            }
            adaptive != null -> {
                val layerBounds = adaptiveLayerBounds()
                adaptive.background?.drawIn(canvas, layerBounds)
                adaptive.foreground?.drawIn(canvas, layerBounds)
            }
            else -> icon.drawIn(canvas, legacyBounds(icon))
        }
        canvas.restoreToCount(layer)
        return bitmap
    }

    private fun monochromeFor(icon: AdaptiveIconDrawable?): Drawable? {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return null
        if (style != IconStyle.Themed) return null
        return icon?.getMonochrome()
    }

    private fun adaptiveLayerBounds(): Rect {
        val extra = (pixels * AdaptiveIconDrawable.getExtraInsetFraction()).roundToInt()
        return Rect(-extra, -extra, pixels + extra, pixels + extra)
    }

    private fun legacyBounds(icon: Drawable): Rect {
        val width = icon.intrinsicWidth.takeIf { it > 0 } ?: pixels
        val height = icon.intrinsicHeight.takeIf { it > 0 } ?: pixels
        val scale = pixels * LEGACY_ICON_FRACTION / maxOf(width, height)
        val left = ((pixels - width * scale) / 2).roundToInt()
        val top = ((pixels - height * scale) / 2).roundToInt()
        return Rect(left, top, pixels - left, pixels - top)
    }
}

private fun Drawable.drawIn(canvas: Canvas, area: Rect) {
    bounds = area
    draw(canvas)
}

private fun squircle(side: Float): Path {
    val middle = side / 2
    val high = side * SQUIRCLE_HANDLE
    val low = side - high
    return Path().apply {
        moveTo(middle, 0f)
        cubicTo(high, 0f, side, low, side, middle)
        cubicTo(side, high, high, side, middle, side)
        cubicTo(low, side, 0f, high, 0f, middle)
        cubicTo(0f, low, low, 0f, middle, 0f)
        close()
    }
}
