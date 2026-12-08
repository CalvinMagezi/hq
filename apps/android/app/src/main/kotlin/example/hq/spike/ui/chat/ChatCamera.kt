package example.hq.spike.ui.chat

import android.content.ActivityNotFoundException
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import example.hq.spike.R
import example.hq.spike.ui.notes.CaptureFiles
import example.hq.spike.ui.notes.PhotoShot
import java.io.File

/**
 * "Take a photo" for the chat: the phone's camera app writes one picture to a file this app owns, and the picture goes to the
 * message like any other attachment. It is the same hand-off the Vault's New sheet uses (`PhotoShot`, `CaptureFiles`), so a
 * cancelled shot leaves nothing behind and a rotation while the camera is open does not lose the file name.
 */
@Composable
fun rememberChatCamera(onPhoto: (Uri) -> Unit, onNotice: (String) -> Unit): () -> Unit {
    val context = LocalContext.current
    var shot by rememberSaveable { mutableStateOf<String?>(null) }
    val dir = { File(context.cacheDir, "captures").apply { mkdirs() } }
    fun uriOf(name: String) = FileProvider.getUriForFile(context, "${context.packageName}.files", File(dir(), name))
    val camera = rememberLauncherForActivityResult(ActivityResultContracts.TakePicture()) { ok ->
        val ended = PhotoShot(shot).finish(ok)
        shot = null
        ended.discard?.let { File(dir(), it).delete() }
        ended.handOver?.let { onPhoto(uriOf(it)) }
    }
    val noCamera = stringResource(R.string.vault_no_camera)
    val denied = stringResource(R.string.vault_camera_denied)
    val launch = {
        val folder = dir()
        CaptureFiles.stale((folder.listFiles() ?: emptyArray()).map { it.name to it.lastModified() }, System.currentTimeMillis(), shot).forEach { File(folder, it).delete() }
        val name = "photo-${System.currentTimeMillis()}.jpg"
        shot = name
        try {
            camera.launch(uriOf(name))
        } catch (e: ActivityNotFoundException) {
            PhotoShot(name).finish(false).discard?.let { File(folder, it).delete() }
            shot = null
            onNotice(noCamera)
        }
    }
    // The manifest declares CAMERA (the pairing scanner uses it), so the camera app refuses to open for us until it is granted.
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted -> if (granted) launch() else onNotice(denied) }
    return remember(camera, ask) {
        {
            val held = ContextCompat.checkSelfPermission(context, android.Manifest.permission.CAMERA) == android.content.pm.PackageManager.PERMISSION_GRANTED
            if (held) launch() else ask.launch(android.Manifest.permission.CAMERA)
        }
    }
}
