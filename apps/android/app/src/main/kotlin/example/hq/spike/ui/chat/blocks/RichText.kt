package example.hq.spike.ui.chat.blocks

import android.content.ActivityNotFoundException
import android.content.ContentUris
import android.content.Context
import android.content.Intent
import android.provider.CalendarContract
import android.provider.ContactsContract
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.foundation.text.InlineTextContent
import androidx.compose.ui.text.Placeholder
import androidx.compose.ui.text.PlaceholderVerticalAlign
import androidx.compose.foundation.text.appendInlineContent
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import example.hq.spike.ui.shell.HqIcons
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.UriHandler
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withLink
import androidx.compose.ui.text.withStyle
import example.hq.spike.ui.theme.Mts

private val IdLinkStyle = TextLinkStyles(SpanStyle(color = Mts.BrandBlue, fontFamily = FontFamily.Monospace, background = Mts.Surface200))
internal val LinkStyle = TextLinkStyles(SpanStyle(color = Mts.BrandBlue, fontWeight = FontWeight.Bold, textDecoration = TextDecoration.Underline))

/** What a tap on each kind of link in a text does. */
class InlineLinks(
    val onOpenNote: (String) -> Unit,
    val onOpenUrl: (String) -> Unit,
    val onOpenCalendar: (CalendarLink) -> Unit = {},
    val onOpenContact: (ContactLink) -> Unit = {},
    val onOpenId: ((String) -> Unit)? = null,
    val style: TextLinkStyles = LinkStyle,
)

/**
 * Inline Markdown for a reply: bold, italic, struck out, code, links, web addresses, `[[wikilinks]]`, and the note references the web
 * app also recognises (a backticked vault path, a link to a `.md` file). A note reference is a blue, bold, underlined link that opens
 * the note; any other link opens in the browser. With [links] null (nothing here can be tapped) a link shows only its words.
 * [outside] puts the small arrow after a link that leaves the app; it needs the text drawn with [ExternalIcon].
 */
fun inlineText(text: String, links: InlineLinks?, outside: Boolean = true): AnnotatedString = buildAnnotatedString { pieces(Inline.parse(text), links, outside) }

private fun AnnotatedString.Builder.pieces(parts: List<Inline>, links: InlineLinks?, outside: Boolean) {
    for (p in parts) when (p) {
        is Inline.Words -> appendWords(p.text, links?.onOpenId)
        is Inline.Bold -> withStyle(SpanStyle(fontWeight = FontWeight.Bold)) { pieces(p.inside, links, outside) }
        is Inline.Italic -> withStyle(SpanStyle(fontStyle = FontStyle.Italic)) { pieces(p.inside, links, outside) }
        is Inline.Struck -> withStyle(SpanStyle(textDecoration = TextDecoration.LineThrough)) { pieces(p.inside, links, outside) }
        is Inline.Code -> codeSpan(p.text, links)
        is Inline.Wiki -> NoteRefs.wikilink(p.inner).let { (target, shown) -> noteLink(NoteRefs.sanitize(target), links) { append(shown) } }
        // A link's own words hold no second link.
        is Inline.Link -> externalOrNote(p.href, links, outside) { pieces(p.label, null, false) }
        is Inline.Url -> externalOrNote(p.url, links, outside) { append(p.url) }
    }
}

/**
 * Plain words, with a long session or task id drawn as a short chip when [onOpenId] is set. The whole id is behind a tap.
 * Code spans and links are not passed through here, so a path or a command that holds an id still copies exactly.
 */
private fun AnnotatedString.Builder.appendWords(words: String, onOpenId: ((String) -> Unit)?) {
    if (onOpenId == null || words.isEmpty()) { append(words); return }
    for (part in IdChips.split(words)) {
        when (part) {
            is IdChips.Part.Words -> append(part.text)
            is IdChips.Part.Id -> withLink(LinkAnnotation.Clickable("id:${part.full}", IdLinkStyle) { onOpenId(part.full) }) { append(IdChips.short(part.full)) }
        }
    }
}

private fun AnnotatedString.Builder.codeSpan(code: String, links: InlineLinks?) {
    val note = if (links == null) null else NoteRefs.fromCode(code)
    if (note != null) noteLink(note, links) { append(code) }
    else withStyle(SpanStyle(fontFamily = FontFamily.Monospace, background = Mts.Surface200)) { append(code) }
}

private fun AnnotatedString.Builder.noteLink(path: String?, links: InlineLinks?, label: AnnotatedString.Builder.() -> Unit) {
    if (path == null || links == null) { label(); return }
    withLink(LinkAnnotation.Clickable("note:$path", links.style) { links.onOpenNote(path) }) { label() }
}

private fun AnnotatedString.Builder.externalOrNote(href: String, links: InlineLinks?, outside: Boolean, label: AnnotatedString.Builder.() -> Unit) {
    if (links == null) { label(); return }
    val note = NoteRefs.fromLink(href) ?: Pictures.fromLink(href)
    val event = CalendarLinks.parse(href)
    val contact = ContactLinks.parse(href)
    when {
        note != null -> noteLink(note, links, label)
        event != null -> withLink(LinkAnnotation.Clickable("calendar:${event.eventId}", links.style) { links.onOpenCalendar(event) }) { label() }
        contact != null -> withLink(LinkAnnotation.Clickable("contact:${contact.contactId}", links.style) { links.onOpenContact(contact) }) { label() }
        href.startsWith("http://") || href.startsWith("https://") -> withLink(LinkAnnotation.Clickable("url:$href", links.style) { links.onOpenUrl(href) }) {
            label()
            if (outside) appendInlineContent(EXTERNAL_ICON, "\u2197")
        }
        else -> label()
    }
}

private const val EXTERNAL_ICON = "external"
private val ExternalIcon = mapOf(
    EXTERNAL_ICON to InlineTextContent(Placeholder(17.sp, 14.sp, PlaceholderVerticalAlign.TextCenter)) {
        Icon(HqIcons.External, null, Modifier.padding(start = 3.dp).fillMaxSize(), tint = Mts.BrandBlue)
    },
)

/** The links of a reply, live: notes through [onOpenNote], the rest in the phone's own browser, calendar and contacts. */
@Composable
internal fun rememberInlineLinks(onOpenNote: (String) -> Unit, onOpenId: ((String) -> Unit)? = null, style: TextLinkStyles = LinkStyle): InlineLinks {
    val uri = LocalUriHandler.current
    val context = LocalContext.current
    return remember(onOpenNote, onOpenId, uri, context, style) {
        InlineLinks(onOpenNote, { openUrl(uri, it) }, { openCalendarEvent(context, it) }, { openContact(context, it) }, onOpenId, style)
    }
}

/** Words shown exactly as typed, with no Markdown, and each web address in them ready to tap. */
fun typedText(text: String, links: InlineLinks): AnnotatedString = buildAnnotatedString {
    append(text)
    for (at in Inline.addresses(text)) {
        val url = text.substring(at)
        addLink(LinkAnnotation.Clickable("url:$url", links.style) { links.onOpenUrl(url) }, at.first, at.last + 1)
    }
}

@Composable
fun rememberTypedText(text: String): AnnotatedString {
    val links = rememberInlineLinks(onOpenNote = {})
    return remember(text, links) { typedText(text, links) }
}

/** Opens a web address. With no browser on the phone the handler throws, and then nothing happens. */
private fun openUrl(uri: UriHandler, url: String) {
    try { uri.openUri(url) } catch (e: IllegalArgumentException) { }
}

/** A paragraph of reply text with its links live. */
@Composable
fun RichText(text: String, style: TextStyle, color: Color, onOpenNote: (String) -> Unit, modifier: Modifier = Modifier, onOpenId: ((String) -> Unit)? = null) {
    val links = rememberInlineLinks(onOpenNote, onOpenId)
    val annotated = remember(text, links) { inlineText(text, links) }
    Text(annotated, style = style, color = color, modifier = modifier, inlineContent = ExternalIcon)
}

/** Opens the event in the phone's calendar app. If none can show it, nothing happens. */
private fun openCalendarEvent(context: Context, link: CalendarLink) {
    val intent = Intent(Intent.ACTION_VIEW, ContentUris.withAppendedId(CalendarContract.Events.CONTENT_URI, link.eventId))
        .putExtra(CalendarContract.EXTRA_EVENT_BEGIN_TIME, link.beginMs)
        .putExtra(CalendarContract.EXTRA_EVENT_END_TIME, link.endMs)
        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    try { context.startActivity(intent) } catch (e: ActivityNotFoundException) { }
}

/** Opens the contact card in the phone's contacts app. If none can show it, nothing happens. */
private fun openContact(context: Context, link: ContactLink) {
    val intent = Intent(Intent.ACTION_VIEW, ContentUris.withAppendedId(ContactsContract.Contacts.CONTENT_URI, link.contactId)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    try { context.startActivity(intent) } catch (e: ActivityNotFoundException) { }
}
