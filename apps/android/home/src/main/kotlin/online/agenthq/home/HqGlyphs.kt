package online.agenthq.home

import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.RectF
import android.provider.MediaStore
import android.provider.Settings
import androidx.core.graphics.PathParser

internal enum class HqGlyph(objectPath: String, actingPath: String) {
    Phone(
        "M14 8h8l3 9-5 3a22 22 0 0 0 9 9l3-5 9 3v8a4 4 0 0 1-4 4C22 39 9 26 10 12a4 4 0 0 1 4-4z",
        "M30 10a10 10 0 0 1 8 8",
    ),
    Messages("M8 12h32v20H22l-8 7v-7H8z", "M16 20h16M16 26h9"),
    Camera("M8 16h8l3-5h10l3 5h8v22H8z", "M24 34a7 7 0 1 0 0-14 7 7 0 0 0 0 14z"),
    Browser("M24 40a16 16 0 1 0 0-32 16 16 0 0 0 0 32z", "M8 24h32M24 8c-7 8-7 24 0 32"),
    Mail("M8 12h32v24H8z", "M8 14l16 12 16-12"),
    Calendar("M8 12h32v28H8zM16 8v8M32 8v8", "M8 22h32"),
    Files("M8 14h12l4 5h16v21H8z", "M8 26h32"),
    Settings("M24 32a8 8 0 1 0 0-16 8 8 0 0 0 0 16z", "M24 6v6M24 36v6M6 24h6M36 24h6"),
    Notes("M10 8h28v32H10z", "M17 18h14M17 25h14M17 32h8"),
    Tasks("M8 12h6v6H8zM8 30h6v6H8z", "M22 15h18M22 33h18"),
    Photos("M8 10h32v28H8z", "M8 32l10-10 8 8 6-6 8 8"),
    Clock("M24 40a16 16 0 1 0 0-32 16 16 0 0 0 0 32z", "M24 15v9l6 4");

    val objectStroke by lazy { PathParser.createPathFromPathData(objectPath) }
    val actingStroke by lazy { PathParser.createPathFromPathData(actingPath) }
    val bounds by lazy {
        val actingBounds = RectF()
        actingStroke.computeBounds(actingBounds, true)
        RectF().apply {
            objectStroke.computeBounds(this, true)
            union(actingBounds)
        }
    }
}

private val knownPackages = mapOf(
    "com.google.android.apps.messaging" to HqGlyph.Messages,
    "com.samsung.android.messaging" to HqGlyph.Messages,
    "com.android.documentsui" to HqGlyph.Files,
    "com.google.android.documentsui" to HqGlyph.Files,
    "com.google.android.apps.nbu.files" to HqGlyph.Files,
    "com.sec.android.app.myfiles" to HqGlyph.Files,
    "com.google.android.keep" to HqGlyph.Notes,
    "com.samsung.android.app.notes" to HqGlyph.Notes,
    "com.google.android.apps.tasks" to HqGlyph.Tasks,
    "com.samsung.android.app.reminder" to HqGlyph.Tasks,
    "com.android.deskclock" to HqGlyph.Clock,
    "com.google.android.deskclock" to HqGlyph.Clock,
    "com.sec.android.app.clockpackage" to HqGlyph.Clock,
)

internal fun resolveHqGlyphs(manager: PackageManager): Map<String, HqGlyph> = buildMap {
    fun addResolved(glyph: HqGlyph, intent: Intent, flags: Int) {
        val packageName = runCatching { manager.resolveActivity(intent, flags)?.activityInfo?.packageName }
            .getOrNull()
        // Android's resolver activity can stand in for a missing default.
        if (packageName != null && packageName != "android") putIfAbsent(packageName, glyph)
    }

    fun addAction(glyph: HqGlyph, action: String) =
        addResolved(glyph, Intent(action), PackageManager.MATCH_DEFAULT_ONLY)

    // Main entry points can omit CATEGORY_DEFAULT.
    fun addCategory(glyph: HqGlyph, category: String) =
        addResolved(glyph, Intent(Intent.ACTION_MAIN).addCategory(category), 0)

    addAction(HqGlyph.Phone, Intent.ACTION_DIAL)
    addCategory(HqGlyph.Messages, Intent.CATEGORY_APP_MESSAGING)
    addAction(HqGlyph.Camera, MediaStore.ACTION_IMAGE_CAPTURE)
    addCategory(HqGlyph.Browser, Intent.CATEGORY_APP_BROWSER)
    addCategory(HqGlyph.Mail, Intent.CATEGORY_APP_EMAIL)
    addCategory(HqGlyph.Calendar, Intent.CATEGORY_APP_CALENDAR)
    addCategory(HqGlyph.Photos, Intent.CATEGORY_APP_GALLERY)
    addAction(HqGlyph.Settings, Settings.ACTION_SETTINGS)
    knownPackages.forEach { (packageName, glyph) -> putIfAbsent(packageName, glyph) }
}
