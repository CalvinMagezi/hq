package example.hq.spike.voice

import android.app.assist.AssistStructure
import android.content.ComponentName
import android.content.Context
import android.content.pm.PackageManager
import android.text.InputType
import android.view.View
import example.hq.spike.data.ScreenShare
import example.hq.spike.finance.MoneyMessageRules

/** One drawn thing on the screen, as far as the text rules care: [AssistNode] adapts Android's, a test builds its own. */
interface ScreenNode {
    val text: CharSequence?
    val visible: Boolean
    val password: Boolean
    val childCount: Int
    fun child(i: Int): ScreenNode
}

/** The text of the screen under the sheet, held in memory only until the sheet closes, and sent only when the owner taps Share. */
data class ScreenText(val share: ScreenShare, val at: Long) {
    val chars: Int get() = share.text.length
}

/** What may be read off a screen and what may not. Pure, so a test can pin every rule. */
object ScreenTextRules {
    /** Matches what HQ takes (`MAX_SCREEN_CHARS`): more would only be cut there. */
    const val MAX_CHARS = 4_000
    /** Below this there is nothing worth a tap (a lone title bar), so no offer is made. */
    const val MIN_CHARS = 40
    private const val MAX_NODES = 3_000
    private const val MAX_DEPTH = 40

    /** The visible text of the trees, top to bottom, one line per drawn piece, with password fields left out and repeats dropped. */
    fun collect(roots: List<ScreenNode>): String {
        val out = StringBuilder()
        var last = ""
        var seen = 0
        fun walk(node: ScreenNode, depth: Int) {
            if (out.length >= MAX_CHARS || seen++ >= MAX_NODES || depth > MAX_DEPTH) return
            if (!node.visible) return
            if (!node.password) {
                val line = node.text?.toString()?.split(Regex("\\s+"))?.filter { it.isNotEmpty() }?.joinToString(" ").orEmpty()
                if (line.isNotEmpty() && line != last) {
                    if (out.isNotEmpty()) out.append('\n')
                    out.append(line)
                    last = line
                }
            }
            for (i in 0 until node.childCount) walk(node.child(i), depth + 1)
        }
        roots.forEach { walk(it, 0) }
        return out.toString().take(MAX_CHARS)
    }

    /** True when the screen's words look like a mobile-money transaction message, so they are never attached to a question. */
    fun moneyMessage(text: String): Boolean = MoneyMessageRules.looksLikeMoneyMessage(text)

    /** The share, or null when this app is never read (the same deny list as the address) or there is too little to be worth offering. */
    fun from(pkg: String?, own: String, appName: String?, roots: List<ScreenNode>, now: Long): ScreenText? {
        if (ScreenContextRules.denied(pkg, own)) return null
        val text = collect(roots)
        if (text.length < MIN_CHARS) return null
        return ScreenText(ScreenShare(appName?.trim().orEmpty(), text), now)
    }

    /** The saved question's second visible line when text went along, so the chat says what HQ was given. */
    fun reference(app: String): String = if (app.isBlank()) "(with the text on my screen)" else "(with the text on my screen from $app)"
}

/** Android's view tree, seen through [ScreenNode]. */
class AssistNode(private val node: AssistStructure.ViewNode) : ScreenNode {
    override val text: CharSequence? get() = node.text
    override val visible: Boolean get() = node.visibility == View.VISIBLE
    override val password: Boolean
        get() {
            val type = node.inputType
            val variation = type and InputType.TYPE_MASK_VARIATION
            return when (type and InputType.TYPE_MASK_CLASS) {
                InputType.TYPE_CLASS_TEXT -> variation == InputType.TYPE_TEXT_VARIATION_PASSWORD ||
                    variation == InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD || variation == InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD
                InputType.TYPE_CLASS_NUMBER -> variation == InputType.TYPE_NUMBER_VARIATION_PASSWORD
                else -> false
            }
        }
    override val childCount: Int get() = node.childCount
    override fun child(i: Int): ScreenNode = AssistNode(node.getChildAt(i))

    companion object {
        /** Every window's root, in the order Android lists them. */
        fun roots(structure: AssistStructure): List<ScreenNode> = (0 until structure.windowNodeCount).map { AssistNode(structure.getWindowNodeAt(it).rootViewNode) }

        /** The app's name as the phone shows it, or null when it cannot be read. */
        fun label(context: Context, component: ComponentName?): String? {
            val pkg = component?.packageName ?: return null
            return try {
                val pm = context.packageManager
                pm.getApplicationLabel(pm.getApplicationInfo(pkg, 0)).toString()
            } catch (e: PackageManager.NameNotFoundException) {
                null
            }
        }
    }
}
