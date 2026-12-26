package example.hq.spike.screen

import android.graphics.Rect
import android.view.accessibility.AccessibilityNodeInfo
import org.json.JSONArray
import org.json.JSONObject

/** What one node of the screen is called and holds, as pure functions so they are tested without a phone. */
object NodeWords {
    fun role(editable: Boolean, checkable: Boolean, clickable: Boolean, type: String, words: String): String = when {
        editable -> "field"
        checkable && type.endsWith("RadioButton") -> "radio"
        checkable -> "checkbox"
        clickable || type.endsWith("Button") -> "button"
        words.isNotBlank() -> "text"
        else -> "other"
    }

    /** A field is named by its description, label or hint, never by what is written in it. Anything else is named by what it says. */
    fun name(editable: Boolean, about: String, label: String, hint: String, text: String): String =
        (if (editable) listOf(about, label, hint) else listOf(about, text, hint)).firstOrNull { it.isNotBlank() }.orEmpty()

    /** What a field or a switch holds. Nothing for a password, or for a hint that only looks like text. */
    fun value(role: String, password: Boolean, hintShown: Boolean, checked: Boolean, text: String): String = when (role) {
        "field" -> if (password || hintShown) "" else text
        "checkbox", "radio" -> if (checked) "on" else "off"
        else -> ""
    }
}

/**
 * The screen as a tree of named things, for HQ to read and press by name. Nodes are numbered in the order they are met, so the
 * same walk finds one again. A walk stops at [MAX_NODES] nodes.
 */
class ScreenTree(private val wanted: Int = -1) {
    private var next = 0

    /** The node numbered [wanted], when the walk met it. */
    var found: AccessibilityNodeInfo? = null
        private set

    fun walk(node: AccessibilityNodeInfo, depth: Int = 0): JSONObject? {
        if (next >= MAX_NODES) return null
        val id = next++
        if (id == wanted) found = node
        val children = JSONArray()
        if (depth < MAX_DEPTH) {
            for (i in 0 until node.childCount) {
                val child = node.getChild(i) ?: continue
                walk(child, depth + 1)?.let(children::put)
            }
        }
        return describe(node).put("id", id).put("children", children)
    }

    companion object {
        private const val MAX_NODES = 1500
        private const val MAX_DEPTH = 40
        private const val MAX_WORDS = 300

        /** One node without its place in the tree. What cannot be seen keeps no words, so it is not listed. */
        fun describe(node: AccessibilityNodeInfo): JSONObject {
            val seen = node.isVisibleToUser
            fun words(c: CharSequence?) = if (seen) c?.toString()?.take(MAX_WORDS).orEmpty() else ""
            val text = if (node.isPassword) "" else words(node.text)
            val hint = words(node.hintText)
            val role = NodeWords.role(node.isEditable, node.isCheckable, node.isClickable, node.className?.toString().orEmpty(), text)
            val name = NodeWords.name(node.isEditable, words(node.contentDescription), words(node.labeledBy?.text), hint, text)
            val at = Rect().also(node::getBoundsInScreen)
            return JSONObject()
                .put("role", role)
                .put("name", name)
                .put("value", if (seen) NodeWords.value(role, node.isPassword, node.isShowingHintText, node.isChecked, text) else "")
                .put("x", at.left)
                .put("y", at.top)
                .put("w", if (seen) at.width() else 0)
                .put("h", if (seen) at.height() else 0)
                .put("disabled", !node.isEnabled)
                .put("focused", node.isFocused)
        }

        /** Whether the node found again is still the one that was read: same kind, same place. */
        fun same(now: JSONObject, asked: JSONObject): Boolean =
            listOf("role", "x", "y", "w", "h").all { now.opt(it)?.toString() == asked.opt(it)?.toString() }
    }
}
