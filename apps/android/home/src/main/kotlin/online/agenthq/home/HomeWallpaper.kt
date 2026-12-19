package online.agenthq.home

import android.app.WallpaperManager
import android.content.Context
import android.util.DisplayMetrics
import android.view.Display
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.IOException

internal class HomeWallpaper : ViewModel() {
    var nextPreset by mutableStateOf(WallpaperPreset.Night)
        private set
    var applying by mutableStateOf(false)
        private set

    fun applyNext(context: Context, display: Display?) {
        if (applying) return
        val screen = screenMetrics(display)
        val preset = nextPreset
        applying = true
        viewModelScope.launch {
            try {
                val applied = withContext(Dispatchers.IO) {
                    applyWallpaper(context, preset, screen)
                }
                if (applied) nextPreset = preset.next()
                else context.showMessage(R.string.wallpaper_apply_failed)
            } finally {
                applying = false
            }
        }
    }

    @Suppress("DEPRECATION")
    private fun screenMetrics(display: Display?): DisplayMetrics =
        DisplayMetrics().also { display?.getRealMetrics(it) }
}

private fun applyWallpaper(context: Context, preset: WallpaperPreset, screen: DisplayMetrics): Boolean {
    if (screen.widthPixels <= 0 || screen.heightPixels <= 0) return false
    return try {
        val manager = WallpaperManager.getInstance(context)
        if (!manager.isWallpaperSupported || !manager.isSetWallpaperAllowed) return false
        val width = clampWallpaperDimension(screen.widthPixels, screen.widthPixels)
        val height = clampWallpaperDimension(screen.heightPixels, screen.heightPixels)
        val bitmap = WallpaperRenderer.render(context, preset, width, height)
        try {
            val targets = WallpaperManager.FLAG_SYSTEM or WallpaperManager.FLAG_LOCK
            manager.setBitmap(bitmap, null, true, targets) > 0
        } finally {
            bitmap.recycle()
        }
    } catch (_: IOException) {
        false
    } catch (_: RuntimeException) {
        false
    }
}
