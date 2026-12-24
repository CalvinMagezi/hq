package online.agenthq.keys

import android.text.InputType
import android.view.inputmethod.EditorInfo

/** What a text box is for, as far as the keys go. */
internal enum class FieldKind(
    val startPage: Page = Page.LETTERS,
    /** The mark left of the space bar: the one this kind of box needs most. */
    val besideSpace: String = ",",
    /** The three marks on the number pad. */
    val padMarks: List<String> = listOf("-", ".", ","),
) {
    TEXT,
    EMAIL(besideSpace = "@"),
    WEB_ADDRESS(besideSpace = "/"),
    NUMBER(Page.PAD),
    PHONE(Page.PAD, padMarks = listOf("+", "*", "#")),
    DATE(Page.PAD, padMarks = listOf("/", ":", "-")),
}

/** What the enter key does here, so it can show it. */
internal enum class EnterKey { NEWLINE, GO, SEARCH, SEND, NEXT, DONE }

internal data class Field(val kind: FieldKind = FieldKind.TEXT, val enter: EnterKey = EnterKey.NEWLINE)

internal fun fieldFor(inputType: Int, imeOptions: Int) = Field(fieldKind(inputType), enterKey(imeOptions))

private fun fieldKind(inputType: Int): FieldKind = when (inputType and InputType.TYPE_MASK_CLASS) {
    InputType.TYPE_CLASS_NUMBER -> FieldKind.NUMBER
    InputType.TYPE_CLASS_PHONE -> FieldKind.PHONE
    InputType.TYPE_CLASS_DATETIME -> FieldKind.DATE
    InputType.TYPE_CLASS_TEXT -> when (inputType and InputType.TYPE_MASK_VARIATION) {
        InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS, InputType.TYPE_TEXT_VARIATION_WEB_EMAIL_ADDRESS -> FieldKind.EMAIL
        InputType.TYPE_TEXT_VARIATION_URI -> FieldKind.WEB_ADDRESS
        else -> FieldKind.TEXT
    }
    else -> FieldKind.TEXT
}

private fun enterKey(imeOptions: Int): EnterKey {
    // A box of several lines sets this to say that enter is a new line, whatever action it also names.
    if (imeOptions and EditorInfo.IME_FLAG_NO_ENTER_ACTION != 0) return EnterKey.NEWLINE
    return when (imeOptions and EditorInfo.IME_MASK_ACTION) {
        EditorInfo.IME_ACTION_GO -> EnterKey.GO
        EditorInfo.IME_ACTION_SEARCH -> EnterKey.SEARCH
        EditorInfo.IME_ACTION_SEND -> EnterKey.SEND
        EditorInfo.IME_ACTION_NEXT, EditorInfo.IME_ACTION_PREVIOUS -> EnterKey.NEXT
        EditorInfo.IME_ACTION_DONE -> EnterKey.DONE
        else -> EnterKey.NEWLINE
    }
}

/**
 * Whether a word may be changed without being asked for. A box of one line that does not ask for it (most search
 * boxes, names, codes) still gets suggestions, but keeps what was typed.
 */
internal fun correctsUnasked(inputType: Int): Boolean {
    if (!suggestionsAllowed(inputType)) return false
    if (inputType and InputType.TYPE_TEXT_FLAG_AUTO_CORRECT != 0) return true
    val webBox = inputType and InputType.TYPE_MASK_VARIATION == InputType.TYPE_TEXT_VARIATION_WEB_EDIT_TEXT
    return !webBox && inputType and InputType.TYPE_TEXT_FLAG_MULTI_LINE != 0
}
