package example.hq.spike.data

import android.app.ActivityManager
import android.app.ApplicationExitInfo
import android.content.Context
import android.os.Build
import example.hq.spike.BuildConfig
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/**
 * Tells the owner's own HQ that this app crashed or stopped answering, so a release that broke something is noticed. A report is the
 * exception's class and the place in HQ's code it came through, never its message, which can quote a note or a message. A crash is
 * written to a file as it happens and sent the next time HQ answers.
 */
object FaultReports {
    private const val FILE = "faults"
    private const val SEEN = "faults-exits-seen"
    private const val KEPT = 20
    private const val OURS = "example.hq."
    private const val DAY_MS = 86_400_000L

    data class Fault(val what: String, val place: String, val build: String)

    fun describe(error: Throwable, build: String): Fault {
        val chain = generateSequence(error) { it.cause }.take(8).toList()
        // The innermost cause says what went wrong; the innermost frame of our own says where.
        val frame = chain.asReversed().firstNotNullOfOrNull { t -> t.stackTrace.firstOrNull { it.className.startsWith(OURS) } }
        return Fault(chain.last().javaClass.name, frame?.let(::spot).orEmpty(), build)
    }

    /**
     * Where a line of code is, as class, method and line: `AssistantSession.open:42`. A release names every file "SourceFile" and
     * may give a place in the method instead of a line, so a file name would say nothing, and tell two faults for one.
     */
    fun spot(frame: StackTraceElement): String = "${frame.className.substringAfterLast('.')}.${frame.methodName}:${frame.lineNumber}"

    /** Writes a crash down, then lets Android close the app as it would have. */
    fun install(filesDir: File) {
        val next = Thread.getDefaultUncaughtExceptionHandler()
        Thread.setDefaultUncaughtExceptionHandler { thread, error ->
            runCatching { keep(filesDir, describe(error, BuildConfig.VERSION_NAME)) }
            next?.uncaughtException(thread, error)
        }
    }

    fun keep(filesDir: File, fault: Fault) {
        val line = listOf(fault.what, fault.place, fault.build).joinToString("\t") { it.replace('\t', ' ').replace('\n', ' ') }
        File(filesDir, FILE).writeText((lines(filesDir) + line).takeLast(KEPT).joinToString("\n"))
    }

    fun waiting(filesDir: File): List<Fault> = lines(filesDir).mapNotNull { line ->
        val parts = line.split('\t')
        if (parts.size == 3) Fault(parts[0], parts[1], parts[2]) else null
    }

    /** Sends what is waiting. A report that does not arrive stays for next time. */
    suspend fun send(app: Context, client: HqClient) {
        noteExits(app, System.currentTimeMillis())
        val faults = waiting(app.filesDir)
        if (faults.isEmpty()) return
        val list = JSONArray()
        for (f in faults) list.put(JSONObject().put("kind", "app_crash").put("what", f.what).put("place", f.place).put("build", f.build))
        client.postJson("/api/faults", JSONObject().put("faults", list))
        File(app.filesDir, FILE).delete()
    }

    /** A stall or a native crash never reaches the handler above, so Android's own record of why the app stopped is read too. */
    private fun noteExits(app: Context, now: Long) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return
        val seen = File(app.filesDir, SEEN)
        val since = seen.takeIf { it.isFile }?.readText()?.trim()?.toLongOrNull() ?: (now - DAY_MS)
        val am = app.getSystemService(ActivityManager::class.java) ?: return
        val exits = am.getHistoricalProcessExitReasons(app.packageName, 0, KEPT).filter { it.timestamp > since }
        for (exit in exits) {
            val what = when (exit.reason) {
                ApplicationExitInfo.REASON_ANR -> "App stopped answering"
                ApplicationExitInfo.REASON_CRASH_NATIVE -> "Native crash"
                else -> continue
            }
            keep(app.filesDir, Fault(what, "", BuildConfig.VERSION_NAME))
        }
        exits.maxOfOrNull { it.timestamp }?.let { seen.writeText(it.toString()) }
    }

    private fun lines(filesDir: File): List<String> = File(filesDir, FILE).takeIf { it.isFile }?.readLines()?.filter { it.isNotBlank() }.orEmpty()
}
