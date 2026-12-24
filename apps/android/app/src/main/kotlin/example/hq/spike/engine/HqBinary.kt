package example.hq.spike.engine

import android.content.Context
import android.content.pm.PackageInfo
import android.content.pm.PackageManager
import android.os.Build
import android.util.Log
import java.io.File
import java.io.IOException
import java.util.concurrent.TimeUnit

/**
 * The hq the app runs. Every process the app starts from hq asks here, except the check of a signed update
 * manifest, which always uses the copy inside the app.
 *
 * The engine package is a second package signed with the app's key. Android checks that signature when it installs
 * it and keeps its files read-only, so running its hq is as trustworthy as running the app's own. It holds no data:
 * the vault, the keys and every setting stay in the app.
 */
object HqBinary {
    const val PACKAGE = "online.agenthq.engine"
    private const val TAG = "hq-engine"
    private const val LIB = "libhq.so"
    private const val PREFS = "engine"
    private const val KEY_SET_ASIDE = "set_aside"
    private const val KEY_CANNOT_RUN = "cannot_run"
    private const val KEY_PROBED = "probed"
    private const val KEY_SHORT_RUNS = "short_runs"
    private const val KEY_WITHDRAWN = "withdrawn"
    private const val KEY_MIN_APP = "min_app."
    private const val PROBE_SECONDS = 10L

    /** [engineCode] is null for the app's own copy. */
    data class Choice(val lib: File, val engineCode: Long?)

    private data class Engine(val code: Long, val lib: File, val updatedAt: Long)

    @Volatile private var chosen: Choice? = null

    fun bundled(context: Context): File = File(context.applicationInfo.nativeLibraryDir, LIB)

    /** The hq to start: the one chosen at the hub's last start, so everything runs the same build. */
    @JvmStatic
    fun current(context: Context): File = chosen?.takeIf { it.lib.isFile }?.lib ?: choose(context).lib

    /** Chooses again. The hub calls it before each start, so a new or set-aside engine takes effect at a restart. */
    @JvmStatic
    @Synchronized
    fun choose(context: Context): Choice {
        val engine = installed(context)
        val choice = engine?.takeIf { status(context, it) is EngineStatus.InUse && starts(context, it) }
            ?.let { Choice(it.lib, it.code) } ?: Choice(bundled(context), null)
        if (choice != chosen) Log.i(TAG, choice.engineCode?.let { "running the engine, build $it" } ?: "running the app's own hq")
        chosen = choice
        return choice
    }

    /** The package whose files the running hq comes from: the web pages are copied from the same one. */
    @JvmStatic
    fun source(context: Context): Context = if ((chosen ?: choose(context)).engineCode == null) context else try {
        context.createPackageContext(PACKAGE, 0)
    } catch (_: PackageManager.NameNotFoundException) {
        context
    }

    fun status(context: Context): EngineStatus {
        val engine = installed(context) ?: return EngineStatus.None
        return status(context, engine)
    }

    private fun status(context: Context, engine: Engine): EngineStatus {
        val p = prefs(context)
        val minApp = p.getLong(KEY_MIN_APP + engine.code, 0).takeIf { it > 0 }
        return EngineLogic.status(
            EngineLogic.Facts(
                engine.code, appCode(context), minApp, p.getLong(KEY_SET_ASIDE, 0), p.getLong(KEY_CANNOT_RUN, 0),
                p.getStringSet(KEY_WITHDRAWN, null).orEmpty().mapNotNull { it.toLongOrNull() }.toSet(),
            ),
        )
    }

    /** Kept from a verified manifest: the oldest app each engine build runs with, and the builds pulled since. */
    fun remember(context: Context, engineCode: Long?, minApp: Long, withdrawn: List<Long>) {
        val edit = prefs(context).edit().putStringSet(KEY_WITHDRAWN, withdrawn.map { it.toString() }.toSet())
        if (engineCode != null && minApp > 0) edit.putLong(KEY_MIN_APP + engineCode, minApp)
        edit.apply()
    }

    /**
     * The hq child ended by itself after [ranMs]. True when that was the last straw and the app now goes back to its
     * own copy, which the next start uses.
     */
    @JvmStatic
    @Synchronized
    fun exited(context: Context, ranMs: Long): Boolean {
        val code = chosen?.engineCode ?: return false
        val p = prefs(context)
        val runs = EngineLogic.shortRuns(p.getInt(KEY_SHORT_RUNS, 0), ranMs)
        if (runs < EngineLogic.SHORT_RUNS) {
            p.edit().putInt(KEY_SHORT_RUNS, runs).apply()
            return false
        }
        Log.w(TAG, "build $code stopped $runs times in a row; back to the app's own hq")
        p.edit().putLong(KEY_SET_ASIDE, code).putInt(KEY_SHORT_RUNS, 0).apply()
        return true
    }

    /** The owner's "go back": the installed engine is left alone until a newer one arrives. */
    fun setAside(context: Context) {
        val engine = installed(context) ?: return
        prefs(context).edit().putLong(KEY_SET_ASIDE, engine.code).putInt(KEY_SHORT_RUNS, 0).apply()
    }

    fun useAgain(context: Context) {
        prefs(context).edit().remove(KEY_SET_ASIDE).remove(KEY_CANNOT_RUN).putInt(KEY_SHORT_RUNS, 0).apply()
    }

    /** The installed engine's build, whether or not it is in use; null when there is none. */
    fun installedCode(context: Context): Long? = installed(context)?.code

    /** A null answer covers no engine at all and one signed by another key, which is never run. */
    private fun installed(context: Context): Engine? = try {
        val pm = context.packageManager
        val info = pm.getPackageInfo(PACKAGE, 0)
        val dir = info.applicationInfo?.nativeLibraryDir
        if (dir == null || pm.checkSignatures(context.packageName, PACKAGE) != PackageManager.SIGNATURE_MATCH) null
        else Engine(codeOf(info), File(dir, LIB), info.lastUpdateTime)
    } catch (_: PackageManager.NameNotFoundException) {
        null
    }

    /** Asks a newly installed engine for its version once, so one this phone cannot run is never given the hub. */
    private fun starts(context: Context, engine: Engine): Boolean {
        val p = prefs(context)
        val key = "${engine.code}:${engine.updatedAt}"
        if (p.getString(KEY_PROBED, null) == key) return true
        val ran = try {
            val out = File(context.cacheDir, "engine-probe.out")
            val pb = ProcessBuilder(engine.lib.path, "--version").redirectErrorStream(true).redirectOutput(out)
            pb.environment()["HOME"] = context.cacheDir.path
            val process = pb.start()
            val ended = process.waitFor(PROBE_SECONDS, TimeUnit.SECONDS)
            if (!ended) process.destroyForcibly()
            out.delete()
            ended && process.exitValue() == 0
        } catch (e: IOException) {
            Log.w(TAG, "build ${engine.code} would not start: ${e.message}")
            false
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
            return false
        }
        if (ran) p.edit().putString(KEY_PROBED, key).remove(KEY_CANNOT_RUN).apply() else p.edit().putLong(KEY_CANNOT_RUN, engine.code).apply()
        return ran
    }

    private fun appCode(context: Context): Long = codeOf(context.packageManager.getPackageInfo(context.packageName, 0))

    private fun codeOf(info: PackageInfo): Long =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) info.longVersionCode else @Suppress("DEPRECATION") info.versionCode.toLong()

    private fun prefs(context: Context) = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
}
