package online.agenthq.home

import android.app.Activity
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Process
import android.provider.Settings

private const val SAMSUNG_HOME = "com.sec.android.app.launcher"
private const val CRASH_MARKER = "home-crashes.txt"

internal class HomeCrashHandler private constructor(
    context: Context,
    private val previous: Thread.UncaughtExceptionHandler?,
) : Thread.UncaughtExceptionHandler {
    // Disk access during initialization would itself leave a gap in crash recording.
    val guard = CrashGuard(marker = { context.filesDir?.resolve(CRASH_MARKER) })

    override fun uncaughtException(thread: Thread, failure: Throwable) {
        runCatching { guard.recordCrash() }
        if (previous != null) {
            previous.uncaughtException(thread, failure)
        } else {
            Process.killProcess(Process.myPid())
        }
    }

    companion object {
        @Synchronized
        fun install(context: Context): HomeCrashHandler {
            val previous = Thread.getDefaultUncaughtExceptionHandler()
            if (previous is HomeCrashHandler) return previous
            return HomeCrashHandler(context, previous).also {
                Thread.setDefaultUncaughtExceptionHandler(it)
            }
        }
    }
}

internal fun Activity.openUsualHome(): Boolean {
    val home = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_HOME)
    val other = runCatching { otherHome(home) }.getOrNull()
    if (other != null && runCatching { startActivity(home.setComponent(other)) }.isSuccess) return true
    return runCatching { startActivity(Intent(Settings.ACTION_HOME_SETTINGS)) }.isSuccess
}

private fun Activity.otherHome(home: Intent): ComponentName? {
    val candidates = packageManager.queryIntentActivities(home, PackageManager.MATCH_DEFAULT_ONLY)
        .map { ComponentName(it.activityInfo.packageName, it.activityInfo.name) }
        .filter { it.packageName != packageName }
    val preferred = packageManager.resolveActivity(home, PackageManager.MATCH_DEFAULT_ONLY)?.activityInfo
        ?.let { ComponentName(it.packageName, it.name) }
    return preferred?.takeIf(candidates::contains) ?: candidates.firstOrNull { it.packageName == SAMSUNG_HOME }
}
