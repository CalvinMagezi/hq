package online.agenthq.home

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.PorterDuff
import android.graphics.PorterDuffXfermode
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
private const val DOT_SPACING_DP = 20f
private const val DOT_ALPHA = 0.14f
private const val FADE_END_ALPHA = 0.9f
// The home mock-up shows the art at this strength so labels stay readable over it.
private const val ART_ALPHA = 0.6f
private const val GRID_SLOPE = 0.57735026f

internal object WallpaperRenderer {
    /** Draws a preset at the supplied, screen-bounded pixel size. */
    fun render(context: Context, preset: WallpaperPreset, widthPx: Int, heightPx: Int): Bitmap {
        val bitmap = createBitmap(widthPx, heightPx)
        val canvas = Canvas(bitmap)
        canvas.drawColor(Tokens.Ground.toArgb())
        val width = widthPx.toFloat()
        val height = heightPx.toFloat()
        val scene = preset.scene
        if (scene != null) {
            drawScene(context, canvas, scene, widthPx, heightPx)
            return bitmap
        }
        when (preset) {
            WallpaperPreset.Night -> drawNight(canvas, width, height)
            WallpaperPreset.Grid -> drawGrid(canvas, width, height)
            else -> drawDusk(canvas, width, height)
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

    private fun drawScene(context: Context, canvas: Canvas, scene: WallpaperScene, widthPx: Int, heightPx: Int) {
        val density = context.resources.displayMetrics.density
        val width = widthPx.toFloat()
        val height = heightPx.toFloat()
        val geometry = sceneGeometry(scene, widthPx, heightPx, density)
        drawDots(canvas, width, height, density)
        drawGlow(canvas, scene, geometry)
        val options = BitmapFactory.Options().apply { inScaled = false }
        val art = BitmapFactory.decodeResource(context.resources, scene.art, options)
        if (art != null) {
            try {
                val save = canvas.save()
                canvas.translate(geometry.left, geometry.top)
                canvas.scale(geometry.scale, geometry.scale)
                val paint = Paint(Paint.FILTER_BITMAP_FLAG).apply {
                    xfermode = PorterDuffXfermode(PorterDuff.Mode.SCREEN)
                    alpha = (ART_ALPHA * 255).toInt()
                }
                canvas.drawBitmap(art, 0f, 0f, paint)
                canvas.restoreToCount(save)
            } finally {
                art.recycle()
            }
        }
        val fade = Paint().apply {
            shader = LinearGradient(
                0f, geometry.fadeTop, 0f, height,
                Tokens.Ground.copy(alpha = 0f).toArgb(), Tokens.Ground.copy(alpha = FADE_END_ALPHA).toArgb(),
                Shader.TileMode.CLAMP,
            )
        }
        canvas.drawRect(0f, geometry.fadeTop, width, height, fade)
    }

    private fun drawDots(canvas: Canvas, width: Float, height: Float, density: Float) {
        val spacing = DOT_SPACING_DP * density
        val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = Tokens.BrandBlue.copy(alpha = DOT_ALPHA).toArgb()
        }
        val radius = density
        var y = spacing / 2f
        while (y < height) {
            var x = spacing / 2f
            while (x < width) {
                canvas.drawCircle(x, y, radius, paint)
                x += spacing
            }
            y += spacing
        }
    }

    private fun drawGlow(canvas: Canvas, scene: WallpaperScene, geometry: SceneGeometry) {
        val paint = Paint().apply {
            shader = RadialGradient(
                0f, 0f, geometry.glowRadiusX,
                scene.glow.copy(alpha = scene.glowAlpha).toArgb(), scene.glow.copy(alpha = 0f).toArgb(),
                Shader.TileMode.CLAMP,
            )
        }
        val save = canvas.save()
        canvas.translate(geometry.centreX, geometry.centreY)
        canvas.scale(1f, geometry.glowRadiusY / geometry.glowRadiusX)
        val r = geometry.glowRadiusX
        canvas.drawRect(-r, -r * 2f, r, r * 2f, paint)
        canvas.restoreToCount(save)
    }
}
