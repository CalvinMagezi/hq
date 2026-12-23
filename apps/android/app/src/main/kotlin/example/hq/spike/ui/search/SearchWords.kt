package example.hq.spike.ui.search

import example.hq.spike.R
import example.hq.spike.ui.shell.Words

/** The words on the Search screen, kept out of the layout so a test can read them. */
object SearchWords {
    const val PREVIEW_ROWS = 5
    const val ASK_MAX = 10

    fun scope(w: Words, s: SearchScope): String = w.s(
        when (s) {
            SearchScope.All -> R.string.search_scope_all
            SearchScope.Notes -> R.string.search_scope_notes
            SearchScope.Tasks -> R.string.search_scope_tasks
            SearchScope.Chats -> R.string.search_scope_chats
            SearchScope.Helpers -> R.string.search_scope_helpers
        },
    )

    fun field(w: Words, s: SearchScope, topics: Boolean = false): String = w.s(
        when (s) {
            SearchScope.All -> R.string.search_everything
            SearchScope.Notes -> R.string.search_field_notes
            SearchScope.Tasks -> R.string.search_field_tasks
            SearchScope.Chats -> if (topics) R.string.topic_search_placeholder else R.string.search_field_chats
            SearchScope.Helpers -> R.string.search_field_helpers
        },
    )

    fun hint(w: Words, s: SearchScope): String = w.s(if (s == SearchScope.Notes) R.string.search_hint_notes else R.string.search_hint_all)

    fun none(w: Words, s: SearchScope): String = w.s(
        when (s) {
            SearchScope.All -> R.string.search_none_all
            SearchScope.Notes -> R.string.search_none_notes
            SearchScope.Tasks -> R.string.search_none_tasks
            SearchScope.Chats -> R.string.search_none_chats
            SearchScope.Helpers -> R.string.search_none_helpers
        },
    )

    fun seeAll(w: Words, count: Int) = example.hq.spike.ui.shell.Counts.showAll(w, count)

    /** The chip: its name before anything is typed; once it is, the count, or none for notes and chats that HQ could not search. */
    fun chip(w: Words, ui: SearchUi, s: SearchScope): String {
        if (ui.query.isBlank()) return scope(w, s)
        val unknown = (s == SearchScope.Notes || s == SearchScope.Chats) && (ui.hqDown || ui.notesFail != null)
        if (unknown) return scope(w, s)
        val n = countOf(ui, s)
        val capped = s == SearchScope.Notes && ui.notesCapped
        return w.s(if (capped) R.string.search_chip_more else R.string.search_chip_count, scope(w, s), n)
    }

    fun countOf(ui: SearchUi, scope: SearchScope) = when (scope) {
        SearchScope.All -> ui.notes.size + ui.tasks.size + ui.chats.size + ui.messages.size + ui.topics.size + ui.helpers.size
        SearchScope.Notes -> ui.notes.size
        SearchScope.Tasks -> ui.tasks.size
        SearchScope.Chats -> ui.chats.size + ui.messages.size + ui.topics.size
        SearchScope.Helpers -> ui.helpers.size
    }

    /** True when there is nothing to show and nothing still on its way; a failed ask of notes is never "nothing matches". */
    fun noMatch(ui: SearchUi): Boolean {
        if (ui.query.isBlank() || ui.loading) return false
        val failed = ui.notesFail != null
        return when (ui.scope) {
            SearchScope.All -> countOf(ui, SearchScope.All) == 0 && ui.tagTopic == null && !failed
            SearchScope.Notes -> ui.notes.isEmpty() && ui.tagTopic == null && !failed
            SearchScope.Tasks -> ui.tasks.isEmpty()
            SearchScope.Chats -> ui.chats.isEmpty() && ui.messages.isEmpty() && ui.topics.isEmpty() && !failed
            SearchScope.Helpers -> ui.helpers.isEmpty()
        }
    }

    /** "12 notes · 48 messages": what the topic a `#tag` names holds. */
    fun tagCounts(w: Words, t: TagTopic): String =
        w.s(R.string.search_tag_counts, w.n(R.plurals.search_tag_notes, t.notes, t.notes), w.n(R.plurals.topic_messages, t.messages, t.messages))

    /** The Ask HQ pill: how many notes it takes (at most [ASK_MAX]) and what it says; null when there are none to take. */
    fun ask(w: Words, notes: Int): String? = when {
        notes <= 0 -> null
        notes == 1 -> w.s(R.string.search_ask_one)
        notes > ASK_MAX -> w.s(R.string.search_ask_first, ASK_MAX)
        else -> w.s(R.string.search_ask_many, notes)
    }

    /** The folder chips: "All folders N" then each folder, or nothing when HQ cut the list and the counts would be wrong. */
    fun folderChips(ui: SearchUi): List<Pair<String?, Int>> {
        val f = ui.folders ?: return emptyList()
        if (ui.scope != SearchScope.Notes || f.isEmpty()) return emptyList()
        return listOf<Pair<String?, Int>>(null to f.values.sum()) + f.entries.sortedWith(compareByDescending<Map.Entry<String, Int>> { it.value }.thenBy { it.key != "Inbox" }.thenBy { it.key }).map { it.key to it.value }
    }

    /** "Projects" or "Projects / Agent-HQ": the folder as the owner reads it. */
    fun trail(folder: String): String = folder.split('/').filter { it.isNotBlank() }.joinToString(" / ")

    /** Who said it, when and where it was written, one line under a message found by its text; the folded and earlier-chat marks follow. */
    fun messageLine(w: Words, hit: example.hq.spike.data.MessageHit, now: java.time.Instant = java.time.Instant.now()): String {
        val who = w.s(if (hit.role == "user") R.string.search_msg_you else R.string.search_msg_hq)
        val via = when (hit.recordedVia) {
            "android" -> w.s(R.string.search_via_android)
            "web" -> w.s(R.string.search_via_web)
            "telegram" -> w.s(R.string.search_via_telegram)
            "discord" -> w.s(R.string.search_via_discord)
            else -> null
        }
        return listOfNotNull(
            who, whenWords(w, hit.createdAt, now), via,
            w.s(R.string.search_msg_folded).takeIf { hit.folded },
            w.s(R.string.search_msg_earlier, hit.threadTitle).takeIf { !hit.inMain && hit.threadTitle.isNotBlank() },
        ).joinToString(" · ")
    }

    /** The tag chips of the topic filter: the active one first, then the tags of the topics found, each once. Without the #. */
    fun topicChips(ui: SearchUi): List<String> =
        (listOfNotNull(ui.topicTag) + ui.topics.map { it.topic.tag }).filter { it.isNotBlank() }.distinctBy { it.lowercase() }.take(SearchMatch.MAX_TAG_CHIPS)

    /** Where a topic stands: "Settled 19 Nov · 52 messages", or "Active 4 Dec · 12 messages" for one still open. */
    fun topicLine(w: Words, hit: example.hq.spike.data.TopicHit): String {
        val messages = w.n(R.plurals.topic_messages, hit.messageCount, hit.messageCount)
        return if (hit.settled) w.s(R.string.topic_search_settled, example.hq.spike.ui.chat.TopicWords.shortDate(hit.settledAt ?: hit.lastActivityAt), messages)
        else w.s(R.string.topic_search_active, example.hq.spike.ui.chat.TopicWords.shortDate(hit.lastActivityAt), messages)
    }

    /** "#portfolio-launch · Tue 3 Nov" for a message filed in a topic; the usual line otherwise. */
    fun topicMessageLine(w: Words, hit: example.hq.spike.data.MessageHit, now: java.time.Instant = java.time.Instant.now()): String {
        val topic = hit.topic ?: return messageLine(w, hit, now)
        return w.s(R.string.topic_search_hit, topic.tag, whenWords(w, hit.createdAt, now).orEmpty())
    }

    /** The time of day for today, "Tue 3 Nov" for this year, and the year too for an earlier one: one long chat spans years. */
    fun whenWords(w: Words, createdAt: String, now: java.time.Instant): String? {
        val at = example.hq.spike.data.Instants.parse(createdAt) ?: return null
        val zone = java.time.ZoneId.systemDefault()
        if (!needsYear(at, now, zone)) return w.clockOrDay(at, now, zone)
        val locale = java.util.Locale.getDefault()
        val pattern = android.text.format.DateFormat.getBestDateTimePattern(locale, "EEEdMMMyyyy")
        return at.atZone(zone).format(java.time.format.DateTimeFormatter.ofPattern(pattern, locale))
    }

    /** True when [at] is not in the same calendar year as [now]. */
    fun needsYear(at: java.time.Instant, now: java.time.Instant, zone: java.time.ZoneId): Boolean = at.atZone(zone).year != now.atZone(zone).year

    fun savedLine(w: Words, ui: SearchUi): String? {
        val at = ui.savedAtMs ?: return null
        return w.s(R.string.search_saved_tasks, w.clockOrDay(java.time.Instant.ofEpochMilli(at), java.time.Instant.now()))
    }

    fun helperLine(w: Words, ui: SearchUi, h: example.hq.spike.ui.helpers.HelperCard): String {
        val base = w.s(R.string.search_helper_row, h.title, h.where, example.hq.spike.ui.helpers.HelperWords.stateWords(w, h.state))
        if (!ui.server) return base
        val at = ui.savedAtMs?.let { w.s(R.string.search_helper_saved, w.clockOrDay(java.time.Instant.ofEpochMilli(it), java.time.Instant.now())) }
        return listOfNotNull(base, w.s(R.string.search_helper_server), at).joinToString(" · ")
    }
}
