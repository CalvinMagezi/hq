package online.agenthq.keys

import android.text.Editable
import android.text.InputType
import android.text.Selection
import android.view.KeyEvent
import android.view.View
import android.view.inputmethod.BaseInputConnection
import android.view.inputmethod.EditorInfo
import java.io.File
import online.agenthq.lexicon.WordIndex
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

/** Whole key presses against a text box, as an app would hold it. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class TypistTest {
    /** [late] holds back the app's reports of the cursor, as a busy app does. */
    private inner class Box(start: String, private val late: Boolean = false) : BaseInputConnection(View(RuntimeEnvironment.getApplication()), true) {
        val text: Editable = Editable.Factory.getInstance().newEditable(start).also { Selection.setSelection(it, start.length) }
        var reads = 0
        var arrows = 0
        var action = 0
        private var reported = start.length to start.length
        private val waiting = ArrayDeque<() -> Unit>()

        override fun getEditable() = text
        override fun getTextBeforeCursor(length: Int, flags: Int) = super.getTextBeforeCursor(length, flags).also { reads++ }
        override fun getTextAfterCursor(length: Int, flags: Int) = super.getTextAfterCursor(length, flags).also { reads++ }
        override fun getSelectedText(flags: Int) = super.getSelectedText(flags).also { reads++ }
        override fun getCursorCapsMode(reqModes: Int) = super.getCursorCapsMode(reqModes).also { reads++ }
        override fun performEditorAction(actionCode: Int) = true.also { action = actionCode }

        fun key(code: Int) {
            val from = Selection.getSelectionStart(text)
            val to = Selection.getSelectionEnd(text)
            if (code == KeyEvent.KEYCODE_DEL && (from != to || from > 0)) text.delete(if (from == to) from - 1 else from, to)
            if (code == KeyEvent.KEYCODE_ENTER) text.replace(from, to, "\n")
            // An arrow past the end of the text would leave the box in a real app, so none may be sent there.
            if (code == KeyEvent.KEYCODE_DPAD_LEFT) Selection.setSelection(text, from - 1).also { arrows++ }
            if (code == KeyEvent.KEYCODE_DPAD_RIGHT) Selection.setSelection(text, to + 1).also { arrows++ }
        }

        fun select(from: Int, to: Int = from) {
            Selection.setSelection(text, from, to)
            report()
        }

        fun report() {
            val now = Selection.getSelectionStart(text) to Selection.getSelectionEnd(text)
            val was = reported
            if (now == was) return
            reported = now
            val tell = { typist.moved(was.first, now.first, now.second) }
            if (late) waiting.add(tell) else tell()
        }

        fun catchUp() {
            while (waiting.isNotEmpty()) waiting.removeFirst()()
        }

        override fun toString() = text.toString()
    }

    private lateinit var box: Box
    private var now = 10_000L
    private val personal = Personal { shippedWords.index.contains(it) }
    private val typist: Typist = Typist({ box }, { box.key(it) }, { shippedWords }, { personal })

    private fun open(
        text: String = "",
        type: Int = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES,
        options: Int = 0,
        late: Boolean = false,
    ) {
        box = Box(text, late)
        typist.open(
            EditorInfo().apply {
                inputType = type
                imeOptions = options
                initialSelStart = text.length
                initialSelEnd = text.length
            },
            restarting = false,
            compact = false,
        )
        typist.refresh()
    }

    private fun press(key: Key) {
        now += 200
        typist.press(key, now)
        box.report()
    }

    private fun press(action: KeyAction) = press(typist.layout.rows.flatten().first { it.action == action })

    /** Types what the keys show, so capitals come from the keyboard and not from here. */
    private fun type(text: String) = text.forEach { c ->
        if (typist.layout.rows.flatten().none { it.label.equals(c.toString(), ignoreCase = true) }) press(KeyAction.SWITCH_PAGE)
        press(typist.layout.rows.flatten().first { it.label.equals(c.toString(), ignoreCase = true) })
    }

    @Test
    fun typingAsksTheAppForNothingOnceItKnowsTheText() {
        open()
        box.reads = 0
        val sentence = "the meeting is at ten and we shall go. "
        type(sentence)
        assertEquals("The meeting is at ten and we shall go. ", box.toString())
        assertEquals(0, box.reads)
        repeat(5) { press(KeyAction.BACKSPACE) }
        assertEquals(0, box.reads)
    }

    @Test
    fun theCursorMovesOneAtATimeAndStopsAtTheEndsOfTheText() {
        open("see you")
        repeat(3) {
            typist.moveCursor(-1)
            box.report()
        }
        type("all ")
        assertEquals("see all you", box.toString())
        repeat(9) {
            typist.moveCursor(1)
            box.report()
        }
        assertEquals(box.text.length, Selection.getSelectionEnd(box.text))
        assertEquals(3 + 3, box.arrows)
    }

    @Test
    fun aPasswordIsNeverReadToMoveTheCursor() {
        open("hunter2", type = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD)
        box.reads = 0
        typist.moveCursor(-1)
        assertEquals(0, box.reads)
        assertEquals(0, box.arrows)
    }

    @Test
    fun aSlipIsFixedAndABackspaceTakesTheFixBack() {
        open()
        type("i saw teh ")
        assertEquals("I saw the ", box.toString())
        press(KeyAction.BACKSPACE)
        assertEquals("I saw teh", box.toString())
        type(" ")
        assertEquals("I saw teh ", box.toString())
    }

    @Test
    fun aLateReportFromABusyAppDoesNotUndoShift() {
        open(late = true)
        type("so ")
        press(KeyAction.SHIFT)
        assertTrue(typist.layout.shifted)
        box.catchUp()
        assertTrue(typist.layout.shifted)
        type("k")
        assertEquals("So K", box.toString())
    }

    @Test
    fun movingTheCursorIsNoticed() {
        open("One two")
        assertFalse(typist.layout.shifted)
        box.select(0)
        assertTrue(typist.layout.shifted)
    }

    @Test
    fun nothingIsSuggestedOrFixedInsideAWordOrOverASelection() {
        open("so teh")
        assertTrue(typist.strip.candidates.isNotEmpty())
        box.select(5)
        assertTrue(typist.strip.candidates.isEmpty())
        type(" ")
        assertEquals("so te h", box.toString())
        open("so teh")
        box.select(3, 6)
        assertTrue(typist.strip.candidates.isEmpty())
        press(KeyAction.BACKSPACE)
        assertEquals("so ", box.toString())
    }

    @Test
    fun aMarkAfterAPickedWordSitsAgainstIt() {
        open()
        type("i saw tomor")
        typist.pick(typist.strip.candidates.first { it.text == "tomorrow" })
        box.report()
        assertEquals("I saw tomorrow ", box.toString())
        type(",")
        assertEquals("I saw tomorrow,", box.toString())
        type(" tomor")
        typist.pick(typist.strip.candidates.first { it.text == "tomorrow" })
        box.report()
        // The space bar out of habit does not make it two.
        type(" x")
        assertEquals("I saw tomorrow, tomorrow x", box.toString())
    }

    @Test
    fun twoSpacesMakeAFullStopAndABackspaceUndoesIt() {
        open()
        type("ok  ")
        assertEquals("Ok. ", box.toString())
        press(KeyAction.BACKSPACE)
        assertEquals("Ok  ", box.toString())
    }

    @Test
    fun aSearchBoxKeepsWhatWasTypedAndSendsItOff() {
        open(type = InputType.TYPE_CLASS_TEXT, options = EditorInfo.IME_ACTION_SEARCH)
        type("teh ")
        assertEquals("Teh ", box.toString())
        press(KeyAction.ENTER)
        assertEquals(EditorInfo.IME_ACTION_SEARCH, box.action)
        assertEquals("Teh ", box.toString())
    }

    @Test
    fun enterIsANewLineWhereABoxHasSeveralAndSendsWhereItSaysSo() {
        val lines = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE
        open(type = lines, options = EditorInfo.IME_ACTION_SEND or EditorInfo.IME_FLAG_NO_ENTER_ACTION)
        type("so teh")
        press(KeyAction.ENTER)
        assertEquals("So the\n", box.toString())
        assertEquals(0, box.action)
        press(KeyAction.BACKSPACE)
        assertEquals("So teh", box.toString())
        open(type = lines, options = EditorInfo.IME_ACTION_SEND)
        type("so teh")
        press(KeyAction.ENTER)
        assertEquals("So teh", box.toString())
        assertEquals(EditorInfo.IME_ACTION_SEND, box.action)
    }

    @Test
    fun aPasswordIsNeverReadNorLearned() {
        open("hunter", InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD)
        type("teh teh ")
        press(KeyAction.BACKSPACE)
        press(KeyAction.ENTER)
        assertEquals(0, box.reads)
        assertEquals("hunterteh teh\n", box.toString())
        assertFalse(typist.strip.visible)
        assertEquals("", personal.save())
    }

    @Test
    fun holdingBackspaceClearsALongTextAndAnEmojiGoesWhole() {
        open("word ".repeat(200))
        repeat(200) {
            typist.repeatDelete(Repeat(0, wholeWord = true))
            box.report()
        }
        assertEquals("", box.toString())
        open("ok \uD83D\uDE00")
        // Left to the app, which knows how many characters make one sign. This box only knows one at a time.
        press(KeyAction.BACKSPACE)
        assertEquals(4, box.text.length)
    }

    @Test
    fun aTextTheAppChangedBehindTheKeyboardIsNotEaten() {
        open()
        type("so teh")
        // Same length and the same cursor, so the app has nothing to report.
        box.text.replace(3, 6, "abc")
        type(" ")
        assertEquals("So abc ", box.toString())
    }

    @Test
    fun theSmallSlipsOfAChatArePutRightAsItIsTyped() {
        open()
        type("howre you? i think its a good day, ill be there on monday. ")
        assertEquals("How're you? I think it's a good day, I'll be there on Monday. ", box.toString())
    }

    @Test
    fun oneBackspaceUndoesAFixToTheWordBeforeAndItStaysUndone() {
        open()
        type("i know its a ")
        assertEquals("I know it's a ", box.toString())
        press(KeyAction.BACKSPACE)
        assertEquals("I know its a", box.toString())
        type(" ")
        assertEquals("I know its a ", box.toString())
    }

    @Test
    fun aWordAndItsNeighbourFixedAtOnceBothComeBack() {
        open()
        type("i know its teh ")
        assertEquals("I know it's the ", box.toString())
        press(KeyAction.BACKSPACE)
        assertEquals("I know its teh", box.toString())
        type(" ")
        assertEquals("I know its teh ", box.toString())
    }

    @Test
    fun aSlipThatOnlyTheWordBeforeCanSettleIsFixedOnTheSpace() {
        val english = English(java.io.File("src/main/res/raw/pairs_en.bin").inputStream().use(WordPairs::read))
        val typist = Typist({ box }, { box.key(it) }, { shippedWords }, { personal }, { english })
        open()
        typist.open(
            EditorInfo().apply { inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES },
            restarting = false,
            compact = false,
        )
        typist.refresh()
        "Could ypu ".forEach { c ->
            val label = c.lowercase()
            val key = typist.layout.rows.flatten().first { it.label.lowercase() == label }
            now += 500
            typist.press(key, now)
        }
        assertEquals("Could you ", box.toString())
    }

    @Test
    fun aSlipLeftInASearchBoxIsNotLearned() {
        repeat(3) {
            open(type = InputType.TYPE_CLASS_TEXT, options = EditorInfo.IME_ACTION_SEARCH)
            type("teh ")
        }
        assertFalse(personal.knows("teh"))
        open()
        type("teh ")
        assertEquals("The ", box.toString())
    }
}
