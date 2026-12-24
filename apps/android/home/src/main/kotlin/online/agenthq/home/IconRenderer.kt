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

private const val CACHE_BYTES = 12 * 1024 * 1024
private const val BYTES_PER_PIXEL = 4
private const val SQUIRCLE_HANDLE = 0.92f
private const val LEGACY_ICON_FRACTION = 0.75f
private const val HQ_CORNER_FRACTION = 0.32f
private const val HQ_CORNER_HANDLE = 0.67f
private const val HQ_BORDER_PIXELS = 1f
private const val GLYPH_GRID = 48f
private const val GLYPH_TILE_FRACTION = 0.59f
private const val GLYPH_STROKE = 3.5f

internal class IconRenderer(
    private val style: IconStyle,
    private val pixels: Int,
    private val dpi: Int,
    private val glyphs: Map<String, HqGlyph>,
) {
    // By the app as it was loaded, so an app that changed is drawn again.
    private val cache = object : LruCache<LaunchableApp, Bitmap>(CACHE_BYTES) {
        override fun sizeOf(key: LaunchableApp, value: Bitmap): Int = value.allocationByteCount
    }
    private val bounds = RectF(0f, 0f, pixels.toFloat(), pixels.toFloat())
    private val isHq = style == IconStyle.Hq
    private val panel = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = (if (isHq) Tokens.MarkGround else Tokens.Panel).toArgb()
    }
    private val border = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Tokens.Hairline.toArgb()
        this.style = Paint.Style.STROKE
        strokeWidth = HQ_BORDER_PIXELS
    }
    private val glyphPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        this.style = Paint.Style.STROKE
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
    }
    private val mask = Paint().apply { xfermode = PorterDuffXfermode(PorterDuff.Mode.SRC_IN) }

    /**
     * Drawn outside any lock, so a frame never waits for the warm-up thread to finish an icon. The cache locks
     * itself and the shared paints are only read; two threads drawing one app at once is harmless.
     */
    fun bitmapFor(app: LaunchableApp): Bitmap? {
        cache.get(app)?.let { return it }
        val bitmap = runCatching { render(app) }.getOrNull() ?: return null
        cache.put(app, bitmap)
        return bitmap
    }

    /**
     * Draws [app] ahead of time and hands it to the graphics card. False when the cache is full, so the caller
     * stops before later icons push out the ones it drew first.
     */
    fun warm(app: LaunchableApp): Boolean {
        if (cache.get(app) != null) return true
        if (cache.size() + pixels * pixels * BYTES_PER_PIXEL > cache.maxSize()) return false
        bitmapFor(app)?.prepareToDraw()
        return true
    }

    private fun render(app: LaunchableApp): Bitmap {
        if (style == IconStyle.System) return app.info.getBadgedIcon(dpi).toBitmap(pixels, pixels)

        val bitmap = createBitmap(pixels, pixels)
        val canvas = Canvas(bitmap)
        // A path of its own: Android does not promise that one path can be drawn from two threads.
        val shape = if (isHq) hqShape() else squircle(pixels.toFloat())
        canvas.drawPath(shape, panel)
        // Compositing into the filled path keeps the mask edges antialiased.
        val layer = canvas.saveLayer(bounds, mask)
        canvas.drawRect(bounds, panel)
        val glyph = glyphs[app.packageName]
        if (glyph == null) drawAppIcon(canvas, app) else drawGlyph(canvas, glyph)
        canvas.restoreToCount(layer)
        if (style == IconStyle.Hq) canvas.drawPath(shape, border)
        return bitmap
    }

    private fun drawAppIcon(canvas: Canvas, app: LaunchableApp) {
        val icon = app.info.getIcon(dpi).mutate()
        val adaptive = icon as? AdaptiveIconDrawable
        val monochrome = monochromeFor(adaptive)
        val tile = tileFor(style, monochrome != null, Build.VERSION.SDK_INT)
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
    }

    private fun drawGlyph(canvas: Canvas, glyph: HqGlyph) {
        val side = pixels * GLYPH_TILE_FRACTION
        val stroke = side * GLYPH_STROKE / GLYPH_GRID
        val area = glyph.bounds
        val scale = (side - stroke) / maxOf(area.width(), area.height())
        val saved = canvas.save()
        canvas.translate(bounds.centerX(), bounds.centerY())
        canvas.scale(scale, scale)
        canvas.translate(-area.centerX(), -area.centerY())
        val paint = Paint(glyphPaint)
        paint.strokeWidth = stroke / scale
        paint.color = Tokens.BrandBlue.toArgb()
        canvas.drawPath(Path(glyph.objectStroke), paint)
        paint.color = Tokens.BrandGreen.toArgb()
        canvas.drawPath(Path(glyph.actingStroke), paint)
        canvas.restoreToCount(saved)
    }

    private fun hqShape(): Path {
        val inset = HQ_BORDER_PIXELS / 2
        val edge = pixels - inset
        val near = pixels * HQ_CORNER_FRACTION
        val far = pixels - near
        val low = near - (near - inset) * HQ_CORNER_HANDLE
        val high = pixels - low
        return Path().apply {
            moveTo(near, inset)
            lineTo(far, inset)
            cubicTo(high, inset, edge, low, edge, near)
            lineTo(edge, far)
            cubicTo(edge, high, high, edge, far, edge)
            lineTo(near, edge)
            cubicTo(low, edge, inset, high, inset, far)
            lineTo(inset, near)
            cubicTo(inset, low, low, inset, near, inset)
            close()
        }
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
