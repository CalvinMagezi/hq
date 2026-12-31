package online.agenthq.keys

import android.text.InputType
import android.text.TextUtils
import android.view.KeyEvent
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import online.agenthq.lexicon.WordList

/**
 * What each key does to the text box, and the keys and suggestions to show for it. The words come from
 * [dictionary], null until it has loaded, and [personal]. [sendKey] sends a key event, for what only one can do.
 */
internal class Typist(
    private val connection: () -> InputConnection?,
    private val sendKey: (Int) -> Unit,
    private val dictionary: () -> WordList?,
    private val personal: () -> Personal?,
    private val english: () -> English = { English.None },
) {
    var layout by mutableStateOf(KeyboardLayout())
        private set
    var strip by mutableStateOf(Strip.Off)
        private set

    private val box = TextBox(connection)
    private var options = 0
    private var capsModes = 0
    private var suggests = false
    private var corrects = false
    private var multiLine = false
    private var secret = false
    /** Off where an app asks for no learning, as private windows do. */
    var learns = false
        private set

    // Held in memory only, for the word just fixed and the word the person took back. Never stored.
    private var lastAuto: AutoCorrection? = null
    private var rejected: String? = null
    private var rejectedPhrase: String? = null
    private var suggested: Pair<String, Suggestions>? = null
    /** The space before the cursor came with a picked suggestion, not from the space bar. */
    private var spaceIsOurs = false
    private var lastShiftAt = 0L
    private var lastSpaceAt = 0L

    fun open(editor: EditorInfo?, restarting: Boolean, compact: Boolean, tablet: Boolean = false) {
        val inputType = editor?.inputType ?: InputType.TYPE_NULL
        options = editor?.imeOptions ?: 0
        capsModes = requestedCapsMode(inputType)
        suggests = suggestionsAllowed(inputType)
        secret = isPassword(inputType)
        corrects = correctsUnasked(inputType)
        multiLine = inputType and InputType.TYPE_MASK_CLASS == InputType.TYPE_CLASS_TEXT &&
            inputType and InputType.TYPE_TEXT_FLAG_MULTI_LINE != 0
        learns = suggests && options and EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING == 0
        val field = fieldFor(inputType, options)
        // Some apps restart the same box after every few letters; what was just done there still counts.
        if (!restarting) {
            forgetLast()
            layout = KeyboardLayout.opening(field, compact, tablet)
        } else if (layout.field.kind != field.kind) {
            layout = KeyboardLayout.opening(field, compact, tablet)
        } else {
            layout = layout.copy(field = field, compact = compact, tablet = tablet)
        }
        box.open(editor?.initialSelStart ?: -1, editor?.initialSelEnd ?: -1)
    }

    fun close() {
        suggests = false
        corrects = false
        learns = false
        forgetLast()
        box.forget()
        strip = Strip.Off
    }

    private fun forgetLast() {
        lastAuto = null
        rejected = null
        rejectedPhrase = null
        suggested = null
        spaceIsOurs = false
        lastShiftAt = 0L
        lastSpaceAt = 0L
    }

    /** Something other than a key changed the text: the mic, a paste. */
    fun textChanged() {
        box.forget()
        lastAuto = null
        spaceIsOurs = false
        refresh()
    }

    /** What the person has taught the keyboard was loaded or erased. */
    fun wordsChanged() {
        suggested = null
        refreshSuggestions()
    }

    /**
     * Moves the cursor one character, left for -1 and right for 1. The end of the text is looked for first: an
     * arrow key past it would take the focus somewhere else. Passwords are never looked at, so not there.
     */
    fun moveCursor(step: Int) {
        if (secret) return
        val now = connection() ?: return
        val there = if (step < 0) now.getTextBeforeCursor(1, 0) else now.getTextAfterCursor(1, 0)
        if (there.isNullOrEmpty()) return
        lastAuto = null
        spaceIsOurs = false
        lastSpaceAt = 0L
        lastShiftAt = 0L
        sendKey(if (step < 0) KeyEvent.KEYCODE_DPAD_LEFT else KeyEvent.KEYCODE_DPAD_RIGHT)
        box.forget()
    }

    fun paste(text: String) {
        box.type(text)
        textChanged()
    }

    fun moved(oldStart: Int, start: Int, end: Int) {
        if (!box.moved(oldStart, start, end)) return
        spaceIsOurs = false
        refresh()
    }

    fun press(key: Key, now: Long) {
        val doubleTap = key.action == KeyAction.SHIFT && now - lastShiftAt < DOUBLE_TAP_MS
        lastShiftAt = if (key.action == KeyAction.SHIFT && !doubleTap) now else 0L
        val secondSpace = key.label == " " && now - lastSpaceAt < DOUBLE_SPACE_MS
        lastSpaceAt = if (key.label == " " && !secondSpace) now else 0L
        layout = layout.after(key, doubleTap)
        val undo = lastAuto
        lastAuto = null
        val ourSpace = spaceIsOurs
        spaceIsOurs = false
        when (key.action) {
            KeyAction.TEXT -> type(key.label, secondSpace, ourSpace)
            KeyAction.BACKSPACE -> if (undo == null || !revert(undo)) backspace()
            KeyAction.ENTER -> enter()
            KeyAction.SWITCH_PAGE -> refreshShift()
            KeyAction.SHIFT -> Unit
        }
    }

    private fun type(label: String, secondSpace: Boolean, ourSpace: Boolean) {
        val separator = label.singleOrNull()?.takeIf(::endsWord)
        if (ourSpace && separator != null && box.before().endsWith(" ")) {
            // The space is there already, and a mark belongs against the word.
            if (separator == ' ' || (separator in CLOSING && box.replace(" ", label))) return refresh()
        }
        if (secondSpace && fullStop()) return
        val fixed = if (separator != null) autoCorrect() else null
        if (!box.type(label)) return
        lastAuto = fixed?.copy(separator = label)
        if (separator != null) learn(separated = true)
        refresh()
    }

    /** One delete. Text the keyboard can see is taken out directly, so it keeps its place among fast key presses. */
    private fun backspace() {
        if (readsText && box.deleteOne()) return refresh()
        // The app acts on a key event in its own time; its report of the cursor moving brings the refresh.
        sendKey(KeyEvent.KEYCODE_DEL)
        box.forget()
    }

    /** The next delete while backspace is held down. */
    fun repeatDelete(repeat: Repeat) {
        lastAuto = null
        spaceIsOurs = false
        val length = if (repeat.wholeWord && readsText) wordDeleteLength(box.before()) else 0
        if (length > 0 && box.delete(length)) refresh() else backspace()
    }

    // "word " and another space gives "word. ". A backspace right after puts the two spaces back.
    private fun fullStop(): Boolean {
        if (!suggests || !box.atWordEnd() || !endsSentenceOnSecondSpace(box.before())) return false
        if (!box.replace(" ", ". ")) return false
        lastAuto = AutoCorrection("  ", ".", " ")
        refresh()
        return true
    }

    private fun enter() {
        // What an action sends off cannot be taken back, so it goes as typed.
        val newLine = layout.field.enter == EnterKey.NEWLINE
        val fixed = if (newLine && multiLine) autoCorrect() else null
        learn(separated = false)
        when {
            !newLine -> {
                connection()?.performEditorAction(options and EditorInfo.IME_MASK_ACTION)
                box.forget()
            }
            multiLine -> if (box.type("\n")) lastAuto = fixed?.copy(separator = "\n")
            else -> {
                sendKey(KeyEvent.KEYCODE_ENTER)
                box.forget()
            }
        }
        refresh()
    }

    fun pick(candidate: Candidate) {
        val word = if (candidate.next) null else (wordAtCursor() ?: return)
        val written = candidate.text + " "
        if (word == null) {
            if (!box.type(written)) return
        } else {
            if (!box.replace(word.text, written)) return refresh()
            if (candidate.typed && learns) {
                personal()?.keep(word.text, midSentence = !word.atSentenceStart)
                suggested = null
            }
        }
        learn(separated = true)
        lastAuto = null
        rejected = null
        rejectedPhrase = null
        spaceIsOurs = true
        lastSpaceAt = 0L
        refresh()
    }

    // Puts right what stands before the cursor: the word just finished, then what only shows beside its
    // neighbour. Run before a separator goes in. Returns what it did so a backspace can take it back.
    private fun autoCorrect(): AutoCorrection? {
        if (!corrects) return null
        val words = dictionary() ?: return null
        val word = fixWord(words)
        val phrase = fixPhrase()
        if (phrase == null) return word
        if (word == null) return AutoCorrection(phrase.old, phrase.new, " ", phrase = phrase.old)
        // Both at once: one backspace puts back what was typed.
        val both = phrase.old.removeSuffix(word.corrected) + word.typed
        return AutoCorrection(both, phrase.new, " ", word = word.word, phrase = both)
    }

    private fun fixWord(words: WordList): AutoCorrection? {
        val word = wordAtCursor() ?: return null
        if (word.text == rejected) return null
        val fix = suggestionsFor(word, words).autoCorrect ?: return null
        return if (box.replace(word.text, fix)) AutoCorrection(word.text, fix, " ", word = word.text) else null
    }

    private fun fixPhrase(): PhraseFix? {
        if (!box.atWordEnd()) return null
        val fix = phraseFix(box.before())?.takeIf { it.old != rejectedPhrase } ?: return null
        return fix.takeIf { box.replace(it.old, it.new) }
    }

    // Backspace right after an autocorrection puts the typed text back, without its separator.
    private fun revert(fixed: AutoCorrection): Boolean {
        if (!box.replace(fixed.corrected + fixed.separator, fixed.typed)) return false
        rejected = fixed.word
        rejectedPhrase = fixed.phrase
        if (learns) fixed.word?.let { personal()?.keep(it, midSentence = false) }
        suggested = null
        refresh()
        return true
    }

    /** Takes note of the word just finished. [separated] when its space or mark is already in the box. */
    private fun learn(separated: Boolean) {
        if (!learns || dictionary() == null || !box.atWordEnd()) return
        val own = personal() ?: return
        val before = if (separated) box.before().dropLast(1) else box.before()
        val (word, start) = lastWord(before) ?: return
        // A slip left as typed (in a box that does not correct) is not taken for a word of one's own.
        val typed = typedWordBefore(before)
        if (typed != null && !own.meant(word) && dictionary()?.let { suggestionsFor(typed, it).autoCorrect } != null) return
        own.learn(previousWord(before.substring(0, start)), word, midSentence = typed?.atSentenceStart == false)
        suggested = null
    }

    /** Nothing is read from a box that takes neither suggestions nor capitals: a password, a number, an address. */
    private val readsText get() = suggests || capsModes != 0

    fun refresh() {
        refreshShift()
        refreshSuggestions()
    }

    private fun refreshShift() {
        if (layout.page != Page.LETTERS || layout.capsLock) return
        val shifted = capsModes != 0 && box.before().let { TextUtils.getCapsMode(it, it.length, capsModes) } != 0
        layout = layout.copy(shifted = shifted)
    }

    private fun wordAtCursor(): TypedWord? = if (box.atWordEnd()) typedWordBefore(box.before()) else null

    private fun refreshSuggestions() {
        if (!suggests) {
            strip = Strip.Off
            return
        }
        // The first call starts the background load; until it lands the strip is empty.
        val words = dictionary()
        val word = if (words != null) wordAtCursor() else null
        if (word?.text != rejected) rejected = null
        val found = if (word != null && words != null) suggestionsFor(word, words) else Suggestions.None
        val candidates = found.candidates.ifEmpty { if (word == null) nextWords() else emptyList() }
        strip = Strip(visible = true, candidates = candidates, autoCorrect = found.autoCorrect.takeIf { corrects && word?.text != rejected })
    }

    // What usually follows the word just typed, offered before the next one is started.
    private fun nextWords(): List<Candidate> {
        if (!box.atWordEnd()) return emptyList()
        val previous = previousWord(box.before()) ?: return emptyList()
        return personal()?.next(previous, 3).orEmpty().filter { alwaysMeans(it) == null }.map { Candidate(it, typed = false, next = true) }
    }

    // A key press and the correction that follows it ask about the same word, so it is looked up once.
    private fun suggestionsFor(word: TypedWord, words: WordList): Suggestions {
        val key = "${word.atSentenceStart}:${word.previous}:${word.text}"
        suggested?.let { (asked, answer) -> if (asked == key) return answer }
        return suggest(word, words, personal(), english()).also { suggested = key to it }
    }
}

private const val DOUBLE_TAP_MS = 350L
private const val DOUBLE_SPACE_MS = 1_100L
/** Marks that sit against the word before them. */
private const val CLOSING = ".,!?;:)]}"

/** [word] is the single word that was changed, [phrase] the typed words that a neighbour changed. */
private data class AutoCorrection(
    val typed: String,
    val corrected: String,
    val separator: String,
    val word: String? = null,
    val phrase: String? = null,
)
