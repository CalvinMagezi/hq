@file:OptIn(androidx.compose.ui.ExperimentalComposeUiApi::class)

package online.agenthq.home

import android.view.inputmethod.EditorInfo
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.InterceptPlatformTextInput
import androidx.compose.ui.platform.PlatformTextInputInterceptor
import androidx.compose.ui.platform.PlatformTextInputMethodRequest
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.sp

private val SearchFieldTextSize = 16.sp

private val PrivateSearchInterceptor = PlatformTextInputInterceptor { request, next ->
    next.startInputMethod(PlatformTextInputMethodRequest { editor ->
        request.createInputConnection(editor).also {
            editor.imeOptions = editor.imeOptions or EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING
        }
    })
}

@Composable
internal fun DrawerSearchField(
    field: TextFieldState,
    opening: DrawerOpening,
    modifier: Modifier,
    submit: () -> Unit,
) {
    val hint = stringResource(R.string.home_search)
    val focus = remember { FocusRequester() }
    val shape = RoundedCornerShape(Tokens.SmallRadius)
    InterceptPlatformTextInput(PrivateSearchInterceptor) {
        BasicTextField(
            state = field,
            modifier = modifier.focusRequester(focus).semantics { contentDescription = hint },
            textStyle = TextStyle(fontFamily = Tokens.Font, color = Tokens.Ink, fontSize = SearchFieldTextSize),
            cursorBrush = SolidColor(Tokens.BrandBlue),
            keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Search),
            lineLimits = TextFieldLineLimits.SingleLine,
            onKeyboardAction = { submit() },
            decorator = { input ->
                Box(
                    Modifier.fillMaxWidth().heightIn(min = Tokens.TouchTarget).background(Tokens.Panel, shape)
                        .border(Dp.Hairline, Tokens.Hairline, shape).padding(horizontal = Tokens.Inset),
                    contentAlignment = Alignment.CenterStart,
                ) {
                    if (field.text.isEmpty()) {
                        BasicText(
                            hint,
                            Modifier.clearAndSetSemantics {},
                            TextStyle(fontFamily = Tokens.Font, color = Tokens.Muted, fontSize = SearchFieldTextSize),
                        )
                    }
                    input()
                }
            },
        )
    }
    LaunchedEffect(opening) {
        if (opening == DrawerOpening.SEARCH) focus.requestFocus()
    }
}
