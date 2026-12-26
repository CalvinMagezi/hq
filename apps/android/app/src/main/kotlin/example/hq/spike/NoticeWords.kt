package example.hq.spike

import android.content.Context
import example.hq.spike.data.AskSignIn
import example.hq.spike.ui.helpers.AnswerWords
import example.hq.spike.ui.inbox.CardKind
import example.hq.spike.ui.inbox.InboxCard

/**
 * What a notification says, in two texts. [general] names who and what kind and never what: it is what is posted by
 * default, because history, watches and listeners keep exactly what was posted. [detail] adds the request's own words and
 * is posted only while the owner has asked for details, the phone is unlocked and has a secure lock.
 */
object NoticeWords {
    data class Words(val title: String, val body: String)

    private const val MAX_BODY = 400
    private const val UNKNOWN_HELPER = "A helper"

    fun general(c: Context, card: InboxCard): Words = when {
        // A reminder is the owner's own words: shown unless they chose to keep them off the lock screen.
        card.kind == CardKind.Reminder ->
            if (AlertPoster.showReminderText(c)) Words(card.title, card.body.ifBlank { c.getString(R.string.notice_reminder_body) })
            else Words(c.getString(R.string.notice_reminder_title), c.getString(R.string.notice_reminder_body))
        // A question HQ asked: its own words are posted by [ask], under the owner's lock-screen switch; this is the fallback.
        card.kind == CardKind.Ask -> Words(c.getString(R.string.ask_notice_title), c.getString(R.string.notice_open_to_see_body))
        card.kind == CardKind.Update -> Words(c.getString(R.string.notice_update_title), c.getString(R.string.notice_update_body))
        card.kind == CardKind.HelperStuck -> Words(c.getString(R.string.notice_helper_stuck_title), c.getString(R.string.notice_stuck_body))
        // A new sign-in is never a task needing an OK, and it is answered in the app, not from the shade.
        card.kind == CardKind.SignIn -> Words(c.getString(R.string.new_signin_title), c.getString(R.string.new_signin_advice))
        // HQ named the kind of ask and its risk: that says more than "open HQ", and still carries none of what the ask holds.
        card.notice != null && card.kind in NAMED_ASKS -> Words(card.notice.label, c.getString(R.string.notice_label_body, tierWords(c, card.notice.tier)))
        card.kind == CardKind.SandboxGrant -> Words(c.getString(R.string.grants_title), c.getString(R.string.notice_open_to_see_body))
        ServerHq.isServer(card.id) -> Words(c.getString(R.string.notice_server_ok_title), c.getString(R.string.notice_open_to_see_body))
        card.kind == CardKind.HelperAsks -> Words(c.getString(R.string.notice_helper_ok_title, helper(card)), c.getString(R.string.notice_open_to_see_body))
        else -> Words(c.getString(R.string.notice_task_ok_title), c.getString(R.string.notice_open_to_see_body))
    }

    /** The kinds of card HQ's label may name; a reminder, an update, a stuck helper and a sign-in word themselves. */
    private val NAMED_ASKS = setOf(CardKind.Approval, CardKind.HelperAsks, CardKind.TaskReview)

    /** Why a notice is in general words. */
    enum class Why { DetailsOff, NoLock, Locked }

    /** The first reason that applies, for a notice posted in general words: the switch, then the lock, else the phone was locked at that moment. */
    fun why(showDetails: Boolean, secure: Boolean): Why = when {
        !showDetails -> Why.DetailsOff
        !secure -> Why.NoLock
        else -> Why.Locked
    }

    /** The one short reason shown under a general notice, so the owner is not left guessing why it says so little. */
    fun whyWords(c: Context, why: Why): String = c.getString(
        when (why) {
            Why.DetailsOff -> R.string.notice_why_details_off
            Why.NoLock -> R.string.notice_why_no_lock
            Why.Locked -> R.string.notice_why_locked
        },
    )

    /** "Low risk", "Medium risk", "High risk" or "Security change" for HQ's tier. */
    fun tierWords(c: Context, tier: String): String = c.getString(
        when (tier) {
            "R0" -> R.string.notice_tier_r0
            "R1" -> R.string.notice_tier_r1
            "R3" -> R.string.notice_tier_r3
            else -> R.string.notice_tier_r2
        },
    )

    /** The longest line a watch is given, and the only characters it is given: it shows an emoji as a box. */
    const val WRIST_MAX = 90

    /** [line] cut to plain ASCII and [WRIST_MAX] characters, whatever HQ sent. Null when nothing is left. */
    fun wristSafe(line: String): String? {
        val ascii = line.map { ch -> if (ch.code in 32..126) ch else ' ' }.joinToString("").split(' ').filter { it.isNotEmpty() }.joinToString(" ")
        if (ascii.isEmpty()) return null
        return if (ascii.length <= WRIST_MAX) ascii else ascii.take(WRIST_MAX - 3).trimEnd() + "..."
    }

    /**
     * The words for a watch: the one line HQ built for it, under a fixed title. Null when HQ sent no line (an older HQ) or the card is
     * not an ask HQ names. The line comes from HQ's own reading of the call and never carries the request's arguments.
     */
    fun wrist(c: Context, card: InboxCard): Words? {
        val line = card.notice?.wristLine?.let(::wristSafe) ?: return null
        if (card.kind !in NAMED_ASKS) return null
        return Words(c.getString(R.string.notice_wrist_title), line)
    }

    /** The longest an option's name is on a button: the shade crops more, and a watch shows less. */
    const val BUTTON_MAX = 24

    /** [label] as a button's name: whitespace tidied, cut with an ellipsis past [BUTTON_MAX]. */
    fun buttonLabel(label: String): String {
        val tidy = label.trim().replace(Regex("\\s+"), " ")
        return if (tidy.length <= BUTTON_MAX) tidy else tidy.take(BUTTON_MAX - 1).trimEnd() + "…"
    }

    /**
     * The words of a question HQ asked. On a watch: a fixed title and the title of the ask as plain ASCII. With HQ's words switched on:
     * the ask's title and its context, which are HQ speaking to the owner and never a request's arguments. Otherwise the general words.
     */
    fun ask(c: Context, card: InboxCard, showText: Boolean, wrist: Boolean): Words {
        if (wrist) {
            val line = wristSafe(card.title)
            if (line != null) return Words(c.getString(R.string.notice_wrist_title), line)
        }
        if (showText && card.title.isNotBlank()) {
            val body = card.body.trim().let { if (it.length > MAX_BODY) it.take(MAX_BODY) + "…" else it }
            return Words(card.title, body.ifBlank { c.getString(R.string.notice_open_to_see_body) })
        }
        return Words(c.getString(R.string.ask_notice_title), c.getString(R.string.notice_open_to_see_body))
    }

    /**
     * The words of a sign-in that waits for this phone. The title carries the number to enter; the body is HQ's line and why it is
     * signing in. They only ever show on an unlocked phone ([AlertPoster.buildSignIn]), so the owner's text switches do not hide them.
     */
    fun signIn(c: Context, card: InboxCard, signIn: AskSignIn): Words {
        val title = signIn.number?.let { c.getString(R.string.sign_in_notice_enter, it, signIn.site) }
            ?: card.title.ifBlank { c.getString(R.string.ask_notice_title) }
        val question = card.ask?.questions?.firstOrNull()?.question?.takeIf { signIn.number == null }
        val body = listOfNotNull(question, card.ask?.context).filter { it.isNotBlank() }.joinToString("\n")
        return Words(title, body.let { if (it.length > MAX_BODY) it.take(MAX_BODY) + "…" else it })
    }

    /** The general title with the card's own body; a task's or an update's own title is never a notification title. */
    fun detail(c: Context, card: InboxCard): Words {
        if (card.kind == CardKind.Reminder) return general(c, card)
        val title = general(c, card).title
        // HQ's one plain line of the whole request, when it sent one: the same words the home card and the desktop show, and the whole of what Allow would do.
        card.reach?.line?.takeIf { card.kind == CardKind.Approval }?.let { return Words(title, it) }
        val own = if (card.kind == CardKind.Update) listOf(card.title, card.body) else listOf(card.body)
        val body = own.filter { it.isNotBlank() }.joinToString("\n").let { if (it.length > MAX_BODY) it.take(MAX_BODY) + "…" else it }
        return Words(title, body.ifBlank { general(c, card).body })
    }

    /** "HQ answered": the words for an answer that is ready, never the reply itself. */
    fun answered(c: Context): Words = Words(c.getString(R.string.notice_answered_title), c.getString(R.string.notice_answered_body))

    /** The words for [count] replies that came while nobody looked: a question is told apart from news, a burst carries its count. */
    fun replied(c: Context, count: Int, needs: Boolean): Words {
        val title = c.getString(if (needs) R.string.notice_reply_needs_title else R.string.notice_answered_title)
        val body = c.getString(if (needs) R.string.notice_reply_needs_body else R.string.notice_answered_body)
        return Words(if (count > 1) c.getString(R.string.notice_reply_count, title, count.toString()) else title, body)
    }

    /** The words a lock screen shows for owners who hide sensitive content. */
    fun publicWords(c: Context, needs: Boolean): Words =
        if (needs) Words(c.getString(R.string.notice_public_needs_title), c.getString(R.string.notice_public_needs_body))
        else Words(c.getString(R.string.notice_public_update_title), c.getString(R.string.notice_public_update_body))

    private fun helper(card: InboxCard): String = AnswerWords.asker(card.title) ?: UNKNOWN_HELPER

    /** A request HQ says takes something away: it shows its details like any other but offers Open only. */
    fun losing(card: InboxCard): Boolean = card.loses
}
