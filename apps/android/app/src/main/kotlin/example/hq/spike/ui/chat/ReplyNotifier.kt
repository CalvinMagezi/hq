package example.hq.spike.ui.chat

import android.Manifest
import android.app.NotificationManager
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import example.hq.spike.AlertPoster
import example.hq.spike.NoticeWords
import example.hq.spike.R
import example.hq.spike.data.ChatEvent
import example.hq.spike.data.TopicRef
import example.hq.spike.ui.chat.blocks.Plain
import example.hq.spike.update.AppVisibility
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

/**
 * The alert for a reply that finished while no device showed the chat: whether to post it, what it says, and where a tap goes.
 * It lives with the process ([example.hq.spike.data.HqServices]), not with a screen: a reply must reach the owner after they
 * swiped the app away or Android took its screen back, while the hub service still holds the socket.
 */
class ReplyNotifier(
    private val app: Context,
    private val scope: CoroutineScope,
    /** The newest answer in a thread, or null when HQ cannot say. */
    private val lastReply: suspend (String) -> String?,
) {
    fun show(event: ChatEvent.ReplyNotice) {
        // HQ already checked; this only covers the moment between its decision and the owner opening the chat.
        if (!wanted()) return
        if (!hasNotificationPermission(app)) return
        val link = event.threadId
        val words = NoticeWords.replied(app, event.count, event.needs)
        aboutThread = if (event.topic != null) event.threadId else null
        val channel = if (event.needs) AlertPoster.NEEDS else AlertPoster.REPLIES
        // The reply's own words are the default, so the lock screen and a watch show what HQ said. The owner can switch them off in Settings.
        if (link == null || !AlertPoster.showReplyText(app)) {
            postReplyNotice(app, link, channel, words.title, words.body, null, event.topic)
            return
        }
        scope.launch {
            val text = replyNoticeText(lastReply(link))
            if (!wanted()) return@launch
            val title = event.topic?.let { app.getString(R.string.topic_notice_in, words.title, it.name) } ?: words.title
            postReplyNotice(app, link, channel, title, text?.line ?: words.body, text?.expanded, event.topic)
        }
    }

    private fun wanted(): Boolean = shouldShowReplyNotice(AppVisibility.visible, AppVisibility.inChat, AppVisibility.talking)

    private fun postReplyNotice(c: Context, threadId: String?, channel: String, title: String, body: String, expanded: String?, topic: TopicRef?) {
        val tap = AlertPoster.open(c, noticeLink(topic, threadId), counted = true)
        val notice = if (expanded != null) AlertPoster.replyNotice(c, channel, title, body, expanded, tap) else AlertPoster.simpleNotice(c, channel, title, body, tap)
        val manager = c.getSystemService(NotificationManager::class.java)
        // A voice question's own "answered" notice for this chat says less than this one does.
        if (threadId != null) manager?.cancel(AlertPoster.notificationId("voice:$threadId"))
        // One id for every reply notice: the newest takes the place of the last, so the shade never fills up.
        manager?.notify(replyNoticeId(), notice)
    }

    private fun hasNotificationPermission(c: Context): Boolean =
        Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
            c.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED
}

/** What a reply notice says of the reply: [line] for the collapsed shade and a watch, [expanded] for the open shade. */
internal data class ReplyNoticeText(val line: String, val expanded: String)

private const val NOTICE_LINE_CHARS = 200
private const val NOTICE_EXPANDED_CHARS = 700

/**
 * The reply's words without markdown, trimmed on a word: one line of up to 200 characters, and the paragraphs of up to 700 more for the
 * expanded shade. Null for a reply with nothing to show (an empty one, or only a code fence) and for one that holds something shaped like a key
 * or a password, since these words are on the lock screen. The notice then keeps its general words.
 */
internal fun replyNoticeText(markdown: String?): ReplyNoticeText? {
    if (markdown.isNullOrBlank() || SecretGuard.find(markdown) != null) return null
    val line = ReplyText.cut(Plain.preview(markdown), NOTICE_LINE_CHARS)
    if (line.isBlank()) return null
    val paragraphs = Plain.strip(markdown).lines().map { it.trim() }.filter { it.isNotEmpty() }.joinToString("\n")
    return ReplyNoticeText(line, ReplyText.cut(paragraphs, NOTICE_EXPANDED_CHARS))
}

private const val REPLY_NOTICE_PREFIX = "reply:"

private fun replyNoticeId(): Int = AlertPoster.notificationId(REPLY_NOTICE_PREFIX)

/** Where a tap on the notice goes: the topic whose chat was answered, else the chat. */
internal fun noticeLink(topic: TopicRef?, threadId: String?): String = when {
    topic != null -> "hq://topics/${topic.id}"
    threadId != null -> "hq://chat/$threadId"
    else -> "hq://chat"
}

/** The topic chat the notice on the shade is about; null for one about the main chat or about several. */
@Volatile private var aboutThread: String? = null

/** The notice says something the owner has not seen while it is about a topic's chat other than the one on screen. */
internal fun noticeAnswered(about: String?, shown: String?): Boolean = shown != null && (about == null || about == shown)

/** The owner is looking at the chat, so the "HQ replied" or "HQ needs you" notice that sent them there has nothing left to say: take it off the shade. */
fun clearReplyNotice(c: Context) {
    if (!noticeAnswered(aboutThread, AppVisibility.shownChat)) return
    c.getSystemService(NotificationManager::class.java)?.cancel(replyNoticeId())
}

/** HQ's reply notice is shown unless the owner opened the chat since HQ decided to send it, or is talking with HQ and hearing it. */
internal fun shouldShowReplyNotice(appVisible: Boolean, inChatPlace: Boolean, talking: Boolean = false): Boolean = !talking && !(appVisible && inChatPlace)
