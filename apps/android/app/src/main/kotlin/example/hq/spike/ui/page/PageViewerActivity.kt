package example.hq.spike.ui.page

import android.annotation.SuppressLint
import android.os.Bundle
import android.webkit.RenderProcessGoneDetail
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import androidx.activity.ComponentActivity
import java.io.File
import java.io.IOException

/** One [SealedPage] on the whole screen; Back closes it. It takes only a file the app itself put in its cache. */
class PageViewerActivity : ComponentActivity() {
    private var web: WebView? = null

    @SuppressLint("SetJavaScriptEnabled")
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val file = intent.getStringExtra(EXTRA_FILE)?.let(::File)
        val html = file?.takeIf { it.canonicalPath.startsWith(cacheDir.canonicalPath + File.separator) }
            ?.let { try { it.readText() } catch (e: IOException) { null } }
        if (file == null || html == null) {
            finish()
            return
        }
        title = file.name
        val view = WebView(this).apply {
            settings.javaScriptEnabled = true
            settings.blockNetworkLoads = true
            settings.allowFileAccess = false
            settings.allowContentAccess = false
            settings.setSupportZoom(true)
            settings.builtInZoomControls = true
            settings.displayZoomControls = false
            webViewClient = object : WebViewClient() {
                // A link or a script that sends the page elsewhere goes nowhere: that is how a page would carry words out.
                override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest) = true

                override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
                    finish()
                    return true
                }
            }
        }
        web = view
        setContentView(FrameLayout(this).apply { fitsSystemWindows = true; addView(view) })
        // No base address: the page has an origin of its own, apart from HQ's and from every website's.
        view.loadDataWithBaseURL(null, SealedPage.seal(html), "text/html", "utf-8", null)
    }

    override fun onDestroy() {
        web?.destroy()
        web = null
        super.onDestroy()
    }

    companion object {
        const val EXTRA_FILE = "file"
    }
}
