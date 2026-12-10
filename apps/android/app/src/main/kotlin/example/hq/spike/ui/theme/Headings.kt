package example.hq.spike.ui.theme

import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics

/** Marks a title or a section label so TalkBack's "headings" gesture can jump from one section of a long screen to the next. */
fun Modifier.asHeading(): Modifier = semantics { heading() }
