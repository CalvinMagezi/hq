package example.hq.spike.screen

import android.accessibilityservice.AccessibilityService
import android.graphics.Color
import android.graphics.PixelFormat
import android.graphics.drawable.GradientDrawable
import android.os.Handler
import android.os.SystemClock
import android.view.Gravity
import android.view.View
import android.view.WindowManager
import android.widget.TextView
import example.hq.spike.R
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * The Stop that floats over whatever app HQ is working in, so the person does not have to find the notice. It is there while
 * HQ is looking at or using this phone, and goes when HQ has left the phone alone for a while. HQ's pictures leave it out and
 * HQ's own taps go through it, so it covers nothing from HQ.
 */
class StopPill(private val service: AccessibilityService, private val main: Handler, private val pressed: () -> Unit) {
    private var view: TextView? = null
    private val away = Runnable { remove() }

    fun show() {
        main.post {
            if (view == null) add()
            main.removeCallbacks(away)
            main.postDelayed(away, QUIET_MS)
        }
    }

    fun hide() {
        main.post {
            main.removeCallbacks(away)
            remove()
        }
    }

    /** Runs [work], a picture of the screen, with the button out of it. */
    fun <T> unseen(work: () -> T): T {
        var hidden = false
        onMain { view?.let { it.visibility = View.INVISIBLE; hidden = true } }
        if (hidden) SystemClock.sleep(SETTLE_MS)
        try {
            return work()
        } finally {
            if (hidden) main.post { view?.visibility = View.VISIBLE }
        }
    }

    /** Runs [work], a touch that starts at [x], [y]. One that starts on the button goes through to the app under it. */
    fun <T> letThrough(x: Int, y: Int, work: () -> T): T {
        var through = false
        onMain { view?.let { if (covers(it, x, y)) { touchable(it, false); through = true } } }
        if (through) SystemClock.sleep(SETTLE_MS)
        try {
            return work()
        } finally {
            if (through) main.post { view?.let { touchable(it, true) } }
        }
    }

    private fun covers(v: View, x: Int, y: Int): Boolean {
        // Just added and not measured yet: where it will be is not known, so let the touch through.
        if (v.width == 0) return true
        val at = IntArray(2).also(v::getLocationOnScreen)
        return x >= at[0] && x < at[0] + v.width && y >= at[1] && y < at[1] + v.height
    }

    private fun add() {
        val density = service.resources.displayMetrics.density
        fun dp(n: Int) = (n * density).toInt()
        val button = TextView(service).apply {
            text = service.getString(R.string.screen_pill_stop)
            setTextColor(Color.WHITE)
            textSize = 14f
            gravity = Gravity.CENTER
            minHeight = dp(44)
            setPadding(dp(20), dp(8), dp(20), dp(8))
            background = GradientDrawable().apply {
                setColor(Color.rgb(176, 0, 32))
                cornerRadius = dp(22).toFloat()
                setStroke(dp(1), Color.WHITE)
            }
            setOnClickListener { pressed() }
        }
        // Top middle, under the status bar: app bars keep their buttons at the ends.
        val params = WindowManager.LayoutParams(
            WindowManager.LayoutParams.WRAP_CONTENT,
            WindowManager.LayoutParams.WRAP_CONTENT,
            WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY,
            FLAGS,
            PixelFormat.TRANSLUCENT,
        ).apply { gravity = Gravity.TOP or Gravity.CENTER_HORIZONTAL }
        runCatching { service.getSystemService(WindowManager::class.java).addView(button, params) }.onSuccess { view = button }
    }

    private fun touchable(v: View, yes: Boolean) {
        val params = v.layoutParams as? WindowManager.LayoutParams ?: return
        params.flags = if (yes) FLAGS else FLAGS or WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE
        runCatching { service.getSystemService(WindowManager::class.java).updateViewLayout(v, params) }
    }

    private fun remove() {
        view?.let { runCatching { service.getSystemService(WindowManager::class.java).removeView(it) } }
        view = null
    }

    /** Views belong to the main thread. The caller is the line to HQ, which may wait. */
    private fun onMain(work: () -> Unit) {
        val done = CountDownLatch(1)
        main.post { work(); done.countDown() }
        done.await(WAIT_MS, TimeUnit.MILLISECONDS)
    }

    private companion object {
        const val FLAGS = WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL
        /** As long as HQ's server counts a screen as in use. */
        const val QUIET_MS = 90_000L
        /** For the screen to be drawn again after a change to the button. */
        const val SETTLE_MS = 80L
        const val WAIT_MS = 500L
    }
}
