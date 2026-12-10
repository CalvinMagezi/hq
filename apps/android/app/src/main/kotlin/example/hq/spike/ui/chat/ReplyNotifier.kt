package example.hq.spike.ui.chat

import android.Manifest
import android.app.Application
import android.app.NotificationManager
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import example.hq.spike.AlertPoster
import example.hq.spike.NoticeWords
import example.hq.spike.data.ChatEvent
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqUnavailable
import example.hq.spike.update.AppVisibility
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch

/** The alert for a reply that finished while no device showed the chat: whether to post it, what it says, and where a tap goes. */
class ReplyNotifier(
    private val app: Application,
    private val client: HqClient,
    private val state: MutableStateFlow<ChatUiState>,
    private val scope: CoroutineScope,
) {
    fun show(event: ChatEvent.ReplyNotice) {
        // HQ already checked; this only covers the moment between its decision and the owner opening the chat.
        if (!shouldShowReplyNotice(AppVisibility.visible, AppVisibility.inChat)) return
        if (!hasNotificationPermission(app)) return
        val link = event.threadId ?: state.value.threadId
        val words = NoticeWords.replied(app, event.count, event.needs)
        val channel = if (event.needs) AlertPoster.NEEDS else AlertPoster.UPDATES
        // A burst or a question says only that: the preview of one reply would be a guess about which one mattered.
        if (event.needs || event.count > 1 || link == null || !AlertPoster.detailsNow(app)) {
            postReplyNotice(app, link, channel, words.title, words.body)
            return
        }
        scope.launch {
            postReplyNotice(app, link, channel, words.title, replyPreview(link) ?: words.body)
        }
    }

    private suspend fun replyPreview(threadId: String): String? {
        val local = if (threadId == state.value.threadId) state.value.messages.lastOrNull { it.speaker == Speaker.Reply }?.text else null
        val raw = local ?: try {
            client.messages(threadId, limit = REPLY_PREVIEW_MESSAGES).lastOrNull { it.role != "user" }?.content
        } catch (e: HqUnavailable) {
            null
        }
        return raw?.trim()?.take(REPLY_PREVIEW_CHARS)?.ifBlank { null }
    }

    private fun postReplyNotice(c: Context, threadId: String?, channel: String, title: String, body: String) {
        val tap = AlertPoster.open(c, if (threadId == null) "hq://chat" else "hq://chat/$threadId", counted = true)
        val notice = AlertPoster.simpleNotice(c, channel, title, body, tap)
        // One id for every reply notice: the newest takes the place of the last, so the shade never fills up.
        c.getSystemService(NotificationManager::class.java)?.notify(replyNoticeId(), notice)
    }

    private fun hasNotificationPermission(c: Context): Boolean =
        Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
            c.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED

    private companion object {
        const val REPLY_PREVIEW_CHARS = 160
        const val REPLY_PREVIEW_MESSAGES = 10
    }
}

private const val REPLY_NOTICE_PREFIX = "reply:"

private fun replyNoticeId(): Int = AlertPoster.notificationId(REPLY_NOTICE_PREFIX)

/** The owner is looking at the chat, so the "HQ replied" or "HQ needs you" notice that sent them there has nothing left to say: take it off the shade. */
fun clearReplyNotice(c: Context) {
    c.getSystemService(NotificationManager::class.java)?.cancel(replyNoticeId())
}

/** HQ's reply notice is shown unless the owner opened the chat since HQ decided to send it. */
internal fun shouldShowReplyNotice(appVisible: Boolean, inChatPlace: Boolean): Boolean = !(appVisible && inChatPlace)
