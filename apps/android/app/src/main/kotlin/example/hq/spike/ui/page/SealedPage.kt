package example.hq.spike.ui.page

import android.content.Context
import android.content.Intent
import java.io.File

/**
 * A web page HQ hands over, or one saved from the web. It opens inside the app, sealed: its own script runs, but it reaches no
 * network, no file, no HQ sign-in, and it cannot leave for another address. Another app would open it with none of that.
 */
object SealedPage {
    /** The same words HQ seals a delivered page with (`PAGE_POLICY` in `hq-tool-api`). */
    private const val POLICY = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; " +
        "font-src data:; media-src data: blob:; form-action 'none'; base-uri 'none'"
    private const val SEAL = "<!doctype html><meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"$POLICY\">\n"
    private val EXTENSIONS = setOf("html", "htm")

    fun isPage(name: String): Boolean = name.substringAfterLast('.', "").lowercase() in EXTENSIONS

    /** [html] with the policy ahead of everything in it, whether or not HQ already put it there. */
    fun seal(html: String): String {
        val body = html.removePrefix("\uFEFF")
        return if (body.startsWith(SEAL)) body else SEAL + body
    }

    /** Shows the downloaded [file] over whatever the owner was looking at. */
    fun open(context: Context, file: File) {
        context.startActivity(
            Intent(context, PageViewerActivity::class.java)
                .putExtra(PageViewerActivity.EXTRA_FILE, file.absolutePath)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
        )
    }
}
