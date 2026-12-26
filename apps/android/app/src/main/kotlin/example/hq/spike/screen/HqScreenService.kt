package example.hq.spike.screen

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.GestureDescription
import android.accessibilityservice.InputMethod
import android.app.KeyguardManager
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Path
import android.graphics.PixelFormat
import android.graphics.Point
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.os.SystemClock
import android.util.Base64
import android.view.Display
import android.view.Gravity
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.WindowManager
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo
import android.view.accessibility.AccessibilityWindowInfo
import android.widget.Toast
import androidx.annotation.RequiresApi
import example.hq.spike.R
import example.hq.spike.control.AuditLine
import example.hq.spike.control.ControlListener
import example.hq.spike.control.PhoneControl
import example.hq.spike.control.Rung
import java.io.ByteArrayOutputStream
import java.io.File
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import org.json.JSONArray
import org.json.JSONObject

/**
 * Screen control (rung 4, docs/security/PHONE_CONTROL.md): HQ on this phone sees the screen and taps and types on it, for the
 * owner's Screens page and, after a yes, for HQ's chat. The owner turns it on twice, in Android's accessibility settings and
 * with the Screen control switch. It does nothing by itself: it answers hq over [ScreenLink], keeps no picture, writes down
 * nothing it saw, and opens no network connection (`ScreenBoundaryTest`).
 */
class HqScreenService : AccessibilityService() {
    private var link: ScreenLink? = null
    private val listener = object : ControlListener {
        override fun onStop(c: Context) { link?.drop(); unwatchSoon(); pill.hide() }
        override fun onRungOff(c: Context, rung: Rung) { if (rung == Rung.Operator) { link?.drop(); unwatchSoon(); pill.hide() } }
    }
    private val hands = HandsOn(SystemClock::elapsedRealtime)
    private val main = Handler(Looper.getMainLooper())
    private val pill = StopPill(this, main, ::stopPressed)
    private var watcher: View? = null
    private val unwatch = Runnable {
        watcher?.let { runCatching { getSystemService(WindowManager::class.java).removeView(it) } }
        watcher = null
    }

    override fun onServiceConnected() {
        PhoneControl.attach(this)
        // Android 11 is the first that lets a service take a picture of the screen.
        if (Build.VERSION.SDK_INT < 30) return
        link?.close()
        link = ScreenLink(File(File(filesDir, "hqhome"), ScreenLink.SOCKET), ::switchedOn) { handle(it) }.also { it.start() }
        PhoneControl.listen(listener)
    }

    override fun onDestroy() {
        link?.close()
        link = null
        main.removeCallbacks(unwatch)
        unwatch.run()
        pill.hide()
        super.onDestroy()
    }

    // Nothing is read as it happens: the screen is only looked at when hq asks.
    override fun onAccessibilityEvent(event: AccessibilityEvent?) = Unit

    override fun onInterrupt() = Unit

    @RequiresApi(33)
    override fun onCreateInputMethod(): InputMethod = InputMethod(this)

    private fun switchedOn(): Boolean = runCatching { Rung.Operator in PhoneControl.state().on }.getOrDefault(false)

    @RequiresApi(30)
    private fun handle(request: JSONObject): JSONObject {
        val op = request.optString("op")
        // Kept out unless HQ says it is the owner: a request that forgets gets the guard.
        val owner = request.optBoolean("owner", false)
        if (!switchedOn()) throw ScreenRefusal("screen_failed", "Screen control is off on the phone.")
        if (!owner && op != "status" && op != "wake" && hands.stopped()) {
            throw ScreenRefusal("taken_over", "The person pressed Stop on the phone. Do not carry on by yourself: tell them, and continue when they say so.")
        }
        return when (op) {
            "status" -> size().let { JSONObject().put("width", it.x).put("height", it.y) }
            "wake" -> JSONObject().also { wake() }
            // The owner's own looks come every second or so; only HQ's are announced and written down.
            "screenshot" -> if (owner) {
                picture(request)
            } else {
                announced("screen.look") { guard(false); pill.show(); pill.unseen { picture(request) } }
            }
            "elements" -> announced("screen.ui") { guard(owner); if (!owner) pill.show(); elements() }
            "tap", "hold", "drag", "swipe", "key", "text", "press", "fill" -> {
                if (!owner && hands.taken()) {
                    throw ScreenRefusal("taken_over", "The person is using the phone, so HQ stopped. Do not carry on by yourself: tell them, and continue when they say so.")
                }
                announced("screen.$op") {
                    if (!ScreenRules.leaves(op, request.optString("key"))) guard(owner)
                    if (!owner) {
                        watchForTouches()
                        pill.show()
                    }
                    when (op) {
                        "press", "fill" -> onNode(op, request)
                        else -> JSONObject().also { act(op, request) }
                    }
                }
            }
            else -> throw ScreenRefusal("invalid", "The phone's app is older than HQ and cannot do that. Update the app.")
        }
    }

    /** The floating Stop: the phone refuses HQ from this moment, and HQ is told so that it asks again before coming back. */
    private fun stopPressed() {
        hands.stop()
        pill.hide()
        unwatchSoon()
        PhoneControl.screenStopped()
        Toast.makeText(this, R.string.screen_pill_stopped, Toast.LENGTH_SHORT).show()
    }

    /** One action through the control door: the HQ is acting notice with its Stop, and one audit line. */
    private fun announced(name: String, work: () -> JSONObject): JSONObject {
        val token = PhoneControl.begin(Rung.Operator, name)
            ?: throw ScreenRefusal("screen_denied", "The phone would not start it. Check that AgentHQ's notifications are on.")
        var outcome = AuditLine.Outcome.Failed
        try {
            return work().also { outcome = AuditLine.Outcome.Ok }
        } catch (e: ScreenRefusal) {
            if (e.code == "screen_denied") outcome = AuditLine.Outcome.Denied
            throw e
        } finally {
            PhoneControl.end(token, name, Rung.Operator, outcome)
        }
    }

    private fun guard(owner: Boolean) {
        if (owner) return
        val front = buildList {
            // The keyboard sits over every app; it says nothing about which one is in front.
            appWindows().forEach { it.root?.packageName?.toString()?.let(::add) }
            rootInActiveWindow?.packageName?.toString()?.let(::add)
        }
        val locked = getSystemService(KeyguardManager::class.java)?.isKeyguardLocked != false
        ScreenRules.allow(false, locked, front, packageName)
    }

    /** What is in front: the keyboard sits over every app, and the touch watcher is HQ's own one pixel. */
    private fun appWindows(): List<AccessibilityWindowInfo> = windows.filter {
        it.type != AccessibilityWindowInfo.TYPE_INPUT_METHOD &&
            !(it.type == AccessibilityWindowInfo.TYPE_ACCESSIBILITY_OVERLAY && it.root?.packageName?.toString() == packageName)
    }

    private fun elements(): JSONObject {
        val tree = ScreenTree()
        val roots = JSONArray()
        appWindows().mapNotNull { it.root }.forEach { root -> tree.walk(root)?.let(roots::put) }
        return JSONObject().put("windows", roots)
    }

    /** Press or fill the node that was read, if it is still there. `done` false asks HQ to tap it instead. */
    private fun onNode(op: String, r: JSONObject): JSONObject {
        val tree = ScreenTree(r.optInt("id_on_screen", -1))
        appWindows().mapNotNull { it.root }.forEach { tree.walk(it) }
        val node = tree.found
        if (node == null || !ScreenTree.same(ScreenTree.describe(node), r)) {
            throw ScreenRefusal("invalid", "The screen changed. Read it again.")
        }
        val done = if (op == "press") {
            node.performAction(AccessibilityNodeInfo.ACTION_CLICK)
        } else {
            node.isEditable && run {
                node.performAction(AccessibilityNodeInfo.ACTION_FOCUS)
                val text = r.optString("text")
                write(node, ScreenRules.Field(text, text.length))
            }
        }
        return JSONObject().put("done", done)
    }

    /**
     * One invisible pixel that Android tells about touches anywhere else, so HQ notices the person. It is there only while HQ
     * is working, and reads nothing: not where the touch was, and not what was under it.
     */
    private fun watchForTouches() {
        hands.hqStep()
        main.post {
            if (watcher == null) {
                val view = View(this).apply {
                    importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
                    setOnTouchListener { _, event ->
                        if (event.actionMasked == MotionEvent.ACTION_OUTSIDE || event.actionMasked == MotionEvent.ACTION_DOWN) hands.touch()
                        false
                    }
                }
                val params = WindowManager.LayoutParams(
                    1,
                    1,
                    WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY,
                    WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                        WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL or
                        WindowManager.LayoutParams.FLAG_WATCH_OUTSIDE_TOUCH,
                    PixelFormat.TRANSLUCENT,
                ).apply { gravity = Gravity.TOP or Gravity.START }
                runCatching { getSystemService(WindowManager::class.java).addView(view, params) }.onSuccess { watcher = view }
            }
            main.removeCallbacks(unwatch)
            main.postDelayed(unwatch, HandsOn.REMEMBER_MS)
        }
    }

    private fun unwatchSoon() {
        main.removeCallbacks(unwatch)
        main.post(unwatch)
    }

    /** The whole screen as it is turned now, in the pixels gestures are given in. */
    @RequiresApi(30)
    private fun size(): Point {
        val bounds = getSystemService(WindowManager::class.java).maximumWindowMetrics.bounds
        return Point(bounds.width(), bounds.height())
    }

    @Suppress("DEPRECATION")
    private fun wake() {
        val power = getSystemService(PowerManager::class.java) ?: return
        if (power.isInteractive) return
        // A locked phone stays locked: this only lights the screen.
        power.newWakeLock(PowerManager.SCREEN_BRIGHT_WAKE_LOCK or PowerManager.ACQUIRE_CAUSES_WAKEUP, "agenthq:screen").acquire(WAKE_MS)
        SystemClock.sleep(400)
    }

    @RequiresApi(30)
    private fun capture(): Bitmap {
        repeat(3) {
            val done = CountDownLatch(1)
            var shot: Bitmap? = null
            var error = 0
            takeScreenshot(Display.DEFAULT_DISPLAY, { it.run() }, object : TakeScreenshotCallback {
                override fun onSuccess(result: ScreenshotResult) {
                    result.hardwareBuffer.use { buffer ->
                        shot = Bitmap.wrapHardwareBuffer(buffer, result.colorSpace)?.copy(Bitmap.Config.ARGB_8888, false)
                    }
                    done.countDown()
                }

                override fun onFailure(code: Int) {
                    error = code
                    done.countDown()
                }
            })
            done.await(WAIT_S, TimeUnit.SECONDS)
            shot?.let { return it }
            if (error != ERROR_TAKE_SCREENSHOT_INTERVAL_TIME_SHORT) {
                throw ScreenRefusal("capture_failed", "The phone would not picture this screen. Some apps do not allow it.")
            }
            SystemClock.sleep(SHOT_GAP_MS)
        }
        throw ScreenRefusal("capture_failed", "The phone is taking pictures too often. Look again in a moment.")
    }

    @RequiresApi(30)
    private fun picture(request: JSONObject): JSONObject {
        val full = capture()
        var width = minOf(full.width, request.optInt("max_width", 1280).coerceIn(320, 2560))
        var quality = request.optInt("quality", 60).coerceIn(20, 90)
        while (true) {
            val height = (full.height.toLong() * width / full.width).toInt().coerceAtLeast(1)
            val small = if (width == full.width) full else Bitmap.createScaledBitmap(full, width, height, true)
            val bytes = ByteArrayOutputStream().also { small.compress(Bitmap.CompressFormat.JPEG, quality, it) }.toByteArray()
            if (small !== full) small.recycle()
            if (bytes.size <= ScreenRules.MAX_JPEG_BYTES) {
                full.recycle()
                return JSONObject().put("jpeg_b64", Base64.encodeToString(bytes, Base64.NO_WRAP)).put("width", width).put("height", height)
            }
            // A busy screen: give up sharpness first, then size.
            if (quality > 40) quality = 40 else width = width * 3 / 4
            if (width < 320) throw ScreenRefusal("capture_failed", "The picture is too large to send.")
        }
    }

    @RequiresApi(30)
    private fun act(op: String, r: JSONObject) {
        val size = size()
        fun spot(x: String, y: String) = Path().apply {
            moveTo(r.optInt(x).coerceIn(0, size.x - 1).toFloat(), r.optInt(y).coerceIn(0, size.y - 1).toFloat())
        }
        fun line() = spot("x", "y").apply {
            lineTo(r.optInt("to_x").coerceIn(0, size.x - 1).toFloat(), r.optInt("to_y").coerceIn(0, size.y - 1).toFloat())
        }
        val ms = r.optLong("ms", 300).coerceIn(50, 2_000)
        fun touch(work: () -> Unit) = pill.letThrough(r.optInt("x"), r.optInt("y"), work)
        when (op) {
            "tap" -> touch { gesture(GestureDescription.StrokeDescription(spot("x", "y"), 0, 60)) }
            "hold" -> touch { gesture(GestureDescription.StrokeDescription(spot("x", "y"), 0, ms)) }
            "swipe" -> touch { gesture(GestureDescription.StrokeDescription(line(), 0, ms)) }
            "drag" -> touch {
                // Held until it is picked up, then carried: two parts of one touch.
                val press = GestureDescription.StrokeDescription(spot("x", "y"), 0, ms, true)
                gesture(press)
                gesture(press.continueStroke(line(), 0, 500, false))
            }
            "key" -> key(r.optString("key"))
            "text" -> type(r.optString("text"))
        }
    }

    private fun gesture(stroke: GestureDescription.StrokeDescription) {
        val done = CountDownLatch(1)
        var finished = false
        hands.gestureStarts()
        val started = dispatchGesture(GestureDescription.Builder().addStroke(stroke).build(), object : GestureResultCallback() {
            override fun onCompleted(description: GestureDescription?) {
                finished = true
                done.countDown()
            }

            override fun onCancelled(description: GestureDescription?) = done.countDown()
        }, main)
        if (started) done.await(WAIT_S, TimeUnit.SECONDS)
        hands.gestureEnds()
        if (!finished) throw ScreenRefusal("screen_failed", "The touch did not go through.")
    }

    private fun focused(): AccessibilityNodeInfo =
        findFocus(AccessibilityNodeInfo.FOCUS_INPUT) ?: throw ScreenRefusal("invalid", "No text field is selected on the phone. Tap one first.")

    @RequiresApi(30)
    private fun key(key: String) {
        val global = when (key) {
            "back" -> GLOBAL_ACTION_BACK
            "homescreen" -> GLOBAL_ACTION_HOME
            "recents" -> GLOBAL_ACTION_RECENTS
            "wake" -> return wake()
            else -> null
        }
        if (global != null) {
            performGlobalAction(global)
            return
        }
        if (key == "pageup" || key == "pagedown") return page(key == "pagedown")
        if (Build.VERSION.SDK_INT >= 33 && sendKey(key)) return
        fieldKey(key)
    }

    /** A page is a swipe over half the screen, as a thumb does it. */
    @RequiresApi(30)
    private fun page(down: Boolean) {
        val size = size()
        val x = size.x / 2f
        val (from, to) = if (down) 0.75f to 0.25f else 0.25f to 0.75f
        gesture(GestureDescription.StrokeDescription(Path().apply { moveTo(x, size.y * from); lineTo(x, size.y * to) }, 0, 300))
    }

    /** The key itself, sent as a keyboard would, where Android allows it. False when no field is taking input. */
    @RequiresApi(33)
    private fun sendKey(key: String): Boolean {
        val input = inputMethod?.currentInputConnection ?: return false
        val menu = when (key) {
            "select_all" -> android.R.id.selectAll
            "copy" -> android.R.id.copy
            "cut" -> android.R.id.cut
            "paste" -> android.R.id.paste
            else -> null
        }
        if (menu != null) {
            input.performContextMenuAction(menu)
            return true
        }
        val code = when (key) {
            "return" -> KeyEvent.KEYCODE_ENTER
            "tab" -> KeyEvent.KEYCODE_TAB
            "backspace" -> KeyEvent.KEYCODE_DEL
            "delete" -> KeyEvent.KEYCODE_FORWARD_DEL
            "up" -> KeyEvent.KEYCODE_DPAD_UP
            "down" -> KeyEvent.KEYCODE_DPAD_DOWN
            "left" -> KeyEvent.KEYCODE_DPAD_LEFT
            "right" -> KeyEvent.KEYCODE_DPAD_RIGHT
            "home" -> KeyEvent.KEYCODE_MOVE_HOME
            "end" -> KeyEvent.KEYCODE_MOVE_END
            else -> return false
        }
        input.sendKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, code))
        input.sendKeyEvent(KeyEvent(KeyEvent.ACTION_UP, code))
        return true
    }

    /** Older Android, or nothing taking input: the same keys done to the selected field's text. */
    @RequiresApi(30)
    private fun fieldKey(key: String) {
        val node = focused()
        val done = when (key) {
            "return" -> node.performAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_IME_ENTER.id)
            "copy" -> node.performAction(AccessibilityNodeInfo.ACTION_COPY)
            "cut" -> node.performAction(AccessibilityNodeInfo.ACTION_CUT)
            "paste" -> node.performAction(AccessibilityNodeInfo.ACTION_PASTE)
            else -> {
                val next = ScreenRules.edit(fieldOf(node), key)
                    ?: throw ScreenRefusal("invalid", "This phone's Android cannot press that key.")
                write(node, next)
            }
        }
        if (!done) throw ScreenRefusal("screen_failed", "The field did not take that.")
    }

    /**
     * What a field holds. A password field only shows dots and a hint is not text, so both count as empty: typing into them on an
     * older Android replaces what was there.
     */
    private fun fieldOf(node: AccessibilityNodeInfo): ScreenRules.Field {
        val text = if (node.isPassword || node.isShowingHintText) "" else node.text?.toString().orEmpty()
        val start = node.textSelectionStart.takeIf { it >= 0 } ?: text.length
        val end = node.textSelectionEnd.takeIf { it >= 0 } ?: start
        return ScreenRules.Field(text, start, end)
    }

    private fun write(node: AccessibilityNodeInfo, field: ScreenRules.Field): Boolean {
        val set = Bundle().apply { putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, field.text) }
        if (!node.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, set)) return false
        val at = Bundle().apply {
            putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_START_INT, field.start)
            putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_END_INT, field.end)
        }
        // Not every field lets its cursor be moved; the text is what matters.
        node.performAction(AccessibilityNodeInfo.ACTION_SET_SELECTION, at)
        return true
    }

    private fun type(text: String) {
        if (Build.VERSION.SDK_INT >= 33) {
            val input = inputMethod?.currentInputConnection
            if (input != null) {
                input.commitText(text, 1, null)
                return
            }
        }
        val node = focused()
        if (!write(node, ScreenRules.insert(fieldOf(node), text))) throw ScreenRefusal("screen_failed", "The field did not take the words.")
    }

    private companion object {
        const val WAIT_S = 5L
        const val SHOT_GAP_MS = 350L
        const val WAKE_MS = 10_000L
    }
}
