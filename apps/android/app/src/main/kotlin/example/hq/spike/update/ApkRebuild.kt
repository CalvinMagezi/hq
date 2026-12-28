package example.hq.spike.update

import android.content.Context
import android.content.pm.PackageManager
import android.util.Log
import example.hq.spike.download.Rebuilt
import java.io.File
import java.io.IOException
import java.util.concurrent.TimeUnit

/**
 * Makes a new APK out of the installed one and a small patch (crates/hq-apkpatch), with the app's own hq as for the
 * signature check. The patch is not trusted: what it makes is kept only when it has the size and SHA-256 the signed
 * manifest names, and Android checks the signature again at the install.
 */
object ApkRebuild {
    private const val TAG = "hq-update"
    private const val WAIT_MINUTES = 5L

    /** Writes [into] and returns true; false leaves nothing behind, and the whole APK is downloaded instead. */
    fun run(context: Context, makes: Rebuilt, patch: File, into: File): Boolean {
        val made = File(into.path + ".making")
        try {
            val installed = context.packageManager.getApplicationInfo(makes.packageName, 0).sourceDir ?: return false
            val pb = ProcessBuilder(File(context.applicationInfo.nativeLibraryDir, "libhq.so").path, "update", "apk-patch", installed, patch.path, made.path)
                .redirectErrorStream(true).redirectOutput(File("/dev/null"))
            pb.environment().apply {
                clear()
                put("HOME", File(context.filesDir, "hqhome").apply { mkdirs() }.path)
                put("TMPDIR", context.cacheDir.path)
                System.getenv("ANDROID_ROOT")?.let { put("ANDROID_ROOT", it) }
                System.getenv("ANDROID_DATA")?.let { put("ANDROID_DATA", it) }
            }
            val child = pb.start()
            child.outputStream.close()
            if (!child.waitFor(WAIT_MINUTES, TimeUnit.MINUTES)) {
                child.destroyForcibly()
                return false
            }
            if (child.exitValue() != 0 || !matches(made, makes)) {
                Log.w(TAG, "the patch did not make the signed APK")
                return false
            }
            into.delete()
            return made.renameTo(into)
        } catch (e: IOException) {
            Log.w(TAG, "patch could not run: ${e.javaClass.simpleName}")
            return false
        } catch (_: PackageManager.NameNotFoundException) {
            return false
        } catch (_: InterruptedException) {
            return false
        } finally {
            made.delete()
        }
    }

    fun matches(apk: File, makes: Rebuilt): Boolean = apk.length() == makes.size && UpdateLogic.sha256Of(apk).equals(makes.sha256, ignoreCase = true)
}
