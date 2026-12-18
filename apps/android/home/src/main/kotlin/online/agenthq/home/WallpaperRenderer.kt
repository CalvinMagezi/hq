package online.agenthq.home

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RadialGradient
import android.graphics.Shader
import androidx.compose.ui.graphics.toArgb
import androidx.core.graphics.createBitmap
import kotlin.math.ceil

private const val GLOW_CENTER_Y = 0.85f
private const val GLOW_RADIUS = 0.48f
private const val GLOW_ALPHA = 0.13f
private const val GRID_COLUMNS = 24
private const val GRID_ALPHA = 0.06f
private const val GRID_SLOPE = 0.57735026f

internal object WallpaperRenderer {
    /** Draws a preset at the supplied, screen-bounded pixel size. */
    fun render(preset: WallpaperPreset, widthPx: Int, heightPx: Int): Bitmap {
        val bitmap = createBitmap(widthPx, heightPx)
        val canvas = Canvas(bitmap)
        canvas.drawColor(Tokens.Ground.toArgb())
        val width = widthPx.toFloat()
        val height = heightPx.toFloat()
        when (preset) {
            WallpaperPreset.Night -> drawNight(canvas, width, height)
            WallpaperPreset.Grid -> drawGrid(canvas, width, height)
            WallpaperPreset.Dusk -> drawDusk(canvas, width, height)
        }
        return bitmap
    }

    private fun drawNight(canvas: Canvas, width: Float, height: Float) {
        val accent = Tokens.BrandBlue
        val paint = Paint().apply {
            shader = RadialGradient(
                width / 2f, height * GLOW_CENTER_Y, minOf(width, height) * GLOW_RADIUS,
                accent.copy(alpha = GLOW_ALPHA).toArgb(), accent.copy(alpha = 0f).toArgb(),
                Shader.TileMode.CLAMP,
            )
        }
        canvas.drawRect(0f, 0f, width, height, paint)
    }

    private fun drawGrid(canvas: Canvas, width: Float, height: Float) {
        val spacing = (minOf(width, height) / GRID_COLUMNS).coerceAtLeast(1f)
        val rise = width * GRID_SLOPE
        val lines = Path()
        var y = -ceil(rise / spacing) * spacing
        while (y <= height + rise) {
            lines.moveTo(0f, y)
            lines.lineTo(width, y + rise)
            lines.moveTo(0f, y)
            lines.lineTo(width, y - rise)
            y += spacing
        }
        val verticalSpacing = spacing / (2f * GRID_SLOPE)
        var x = 0f
        while (x <= width) {
            lines.moveTo(x, 0f)
            lines.lineTo(x, height)
            x += verticalSpacing
        }
        canvas.drawPath(lines, Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = Tokens.Ink.copy(alpha = GRID_ALPHA).toArgb()
            style = Paint.Style.STROKE
        })
    }

    private fun drawDusk(canvas: Canvas, width: Float, height: Float) {
        val paint = Paint().apply {
            shader = LinearGradient(
                0f, 0f, 0f, height, Tokens.Ground.toArgb(), Tokens.Panel.toArgb(), Shader.TileMode.CLAMP,
            )
        }
        canvas.drawRect(0f, 0f, width, height, paint)
    }
}
