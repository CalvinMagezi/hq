package example.hq.spike.ui.theme

import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType

/**
 * The keyboard each kind of text field asks for.
 *
 * Compose's own default is no capital letters and no say about autocorrect, so a field that passes nothing
 * opens in lower case (the chat box did, while every other app on the phone starts a sentence with a capital).
 * Every text field in the app names one of these, and `KeyboardOptionsTest` fails the build when one does not.
 */
object HqKeyboard {
    /** Prose the owner writes: chat, notes, comments, task text, job briefs, names and titles. A capital after each full stop. */
    val Sentences = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences, autoCorrectEnabled = true, keyboardType = KeyboardType.Text)

    /** Looking something up: no capital, no autocorrect (tags and file names must not be "fixed"), and the key says Search. */
    val Search = KeyboardOptions(capitalization = KeyboardCapitalization.None, autoCorrectEnabled = false, keyboardType = KeyboardType.Text, imeAction = ImeAction.Search)

    /** Text that has to stay exactly as typed: find and replace, cell contents, safety words. */
    val Plain = KeyboardOptions(capitalization = KeyboardCapitalization.None, autoCorrectEnabled = false, keyboardType = KeyboardType.Text)

    /** Short codes shown in capitals. */
    val Code = KeyboardOptions(capitalization = KeyboardCapitalization.Characters, autoCorrectEnabled = false, keyboardType = KeyboardType.Ascii)

    /** A web address or a pairing link. */
    val Address = KeyboardOptions(capitalization = KeyboardCapitalization.None, autoCorrectEnabled = false, keyboardType = KeyboardType.Uri)

    /** A key, token or password: the keyboard keeps it out of suggestions and its own learning. */
    val Secret = KeyboardOptions(capitalization = KeyboardCapitalization.None, autoCorrectEnabled = false, keyboardType = KeyboardType.Password)

    /** A count. */
    val Number = KeyboardOptions(capitalization = KeyboardCapitalization.None, autoCorrectEnabled = false, keyboardType = KeyboardType.Number)

    /** What the Search key on the keyboard does: put the keyboard away so the results show. The search itself already ran as the person typed. */
    @Composable
    fun searchActions(): KeyboardActions {
        val keyboard = LocalSoftwareKeyboardController.current
        val focus = LocalFocusManager.current
        return KeyboardActions(onSearch = { keyboard?.hide(); focus.clearFocus() })
    }
}
