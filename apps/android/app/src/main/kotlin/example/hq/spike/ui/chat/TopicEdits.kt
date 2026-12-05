package example.hq.spike.ui.chat

import android.app.Application
import example.hq.spike.R
import example.hq.spike.data.FoldOffer
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.Topic
import example.hq.spike.data.TopicActionResult
import example.hq.spike.data.TopicRef
import example.hq.spike.data.TopicTarget
import example.hq.spike.data.foldMessages
import example.hq.spike.data.keepTopicOpen
import example.hq.spike.data.listTopics
import example.hq.spike.data.mergeTopic
import example.hq.spike.data.moveMessages
import example.hq.spike.data.removeTopic
import example.hq.spike.data.renameTopic
import example.hq.spike.data.topicDetail
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/**
 * Topics changed by hand: picking messages to fold or move (T-Phone-Fold), "Fix this topic" (T-Phone-Fix), the topic list a fold, a move or a
 * merge picks from, and HQ's fold suggestion (T-Phone-Suggest). Each change goes through [TopicActions], which says what happened and offers Undo.
 */
class TopicEdits(
    private val app: Application,
    private val client: HqClient,
    private val state: MutableStateFlow<ChatUiState>,
    private val scope: CoroutineScope,
    private val actions: TopicActions,
    private val topics: TopicsController,
    private val declines: FoldDeclineStore,
) {
    private var searching: Job? = null

    private fun topicsUi(f: (TopicsUi) -> TopicsUi) = state.update { it.copy(topics = f(it.topics)) }
    private fun pick(f: (TopicPick) -> TopicPick) = topicsUi { t -> t.copy(pick = t.pick?.let(f)) }
    private fun fix(f: (TopicFix) -> TopicFix) = topicsUi { t -> t.copy(fix = t.fix?.let(f)) }

    private fun nameOf(r: TopicActionResult, fallback: String) = r.topics.firstOrNull()?.ref?.name ?: fallback

    // ---- picking

    /** "Fold into a topic" on a message: selection mode starts with that message ticked. */
    fun startFold(id: String) {
        state.update { it.copy(pressed = null, topics = it.topics.copy(pick = TopicPick(PickMode.Fold, setOf(id)))) }
    }

    /** "Move messages out" from Fix: the topic's page opens if it is not open, and its messages are picked. */
    fun startMove(ref: TopicRef) {
        val open = state.value.topics.page?.topic?.id == ref.id
        if (!open) topics.openTopic(ref, null)
        topicsUi { it.copy(fix = null, pick = TopicPick(PickMode.Move, from = ref)) }
    }

    fun toggle(id: String) = pick { it.copy(ids = TopicPicks.toggled(it.ids, id)) }

    fun cancelPick() = topicsUi { it.copy(pick = null, choice = null) }

    fun setName(text: String) = pick { it.copy(name = text.take(MAX_NAME)) }

    fun clearInto() = pick { it.copy(into = null) }

    /** Fold the picked messages into the topic named in the bar, or into the one chosen. */
    fun fold() {
        val s = state.value
        val p = s.topics.pick?.takeIf { it.mode == PickMode.Fold && !it.busy } ?: return
        val ids = TopicPicks.inOrder(s.messages, p.ids)
        val name = p.name.trim()
        if (ids.isEmpty() || (p.into == null && name.isEmpty())) return
        val target = p.into?.let { TopicTarget.Existing(it.id) } ?: TopicTarget.Named(name)
        pick { it.copy(busy = true) }
        actions.act(
            done = { r -> foldedLine(ids.size, nameOf(r, p.into?.name ?: name)) },
            onDone = { topicsUi { it.copy(pick = null) } },
            onFail = { pick { it.copy(busy = false) } },
        ) { op -> client.foldMessages(ids, target, op) }
    }

    /** Move the picked messages of the open topic to [to] (a topic, or loose). */
    fun move(to: TopicTarget) {
        val s = state.value
        val p = s.topics.pick?.takeIf { it.mode == PickMode.Move && !it.busy } ?: return
        val from = p.from ?: return
        val ids = TopicPicks.inOrder(s.topics.page?.messages.orEmpty(), p.ids)
        if (ids.isEmpty()) return
        pick { it.copy(busy = true) }
        actions.act(
            done = { app.resources.getQuantityString(R.plurals.topic_done_move, ids.size, ids.size) },
            onDone = { topicsUi { it.copy(pick = null, choice = null) } },
            onFail = { pick { it.copy(busy = false) } },
        ) { op -> client.moveMessages(from.id, ids, to, op) }
    }

    private fun foldedLine(n: Int, name: String) = app.resources.getQuantityString(R.plurals.topic_done_fold, n, n, name)

    // ---- the list to choose a topic from

    fun choose(purpose: ChoosePurpose, exclude: String? = null) {
        topicsUi { it.copy(choice = TopicChoice(purpose, exclude)) }
        load("")
    }

    fun closeChoice() = topicsUi { it.copy(choice = null) }

    fun setQuery(text: String) {
        topicsUi { t -> t.copy(choice = t.choice?.copy(query = text)) }
        searching?.cancel()
        searching = scope.launch { delay(SEARCH_MS); load(text) }
    }

    private fun load(query: String) {
        val exclude = state.value.topics.choice?.exclude
        scope.launch {
            val found = try { client.listTopics(query = query) } catch (e: HqUnavailable) { null }
            topicsUi { t ->
                // An answer for words the owner has since changed is dropped.
                val c = t.choice?.takeIf { it.query.trim() == query.trim() } ?: return@topicsUi t
                t.copy(choice = if (found == null) c.copy(failed = true) else c.copy(failed = false, topics = found.filter { it.ref.id != exclude }))
            }
        }
    }

    /** A topic was tapped in the list: what it was opened for happens. */
    fun choice(topic: Topic) {
        val c = state.value.topics.choice ?: return
        topicsUi { it.copy(choice = null) }
        when (c.purpose) {
            ChoosePurpose.FoldInto -> pick { it.copy(into = topic.ref) }
            ChoosePurpose.MoveTo -> move(TopicTarget.Existing(topic.ref.id))
            ChoosePurpose.MergeInto -> merge(topic.ref)
        }
    }

    // ---- fix this topic

    /** Opens "Fix this topic"; whether the topic is kept open is read from the topic. */
    fun openFix(ref: TopicRef) {
        topicsUi { it.copy(fix = TopicFix(ref)) }
        scope.launch {
            val detail = (try { client.topicDetail(ref.id) } catch (e: HqUnavailable) { null }) ?: return@launch
            fix { f -> if (f.ref.id == ref.id) f.copy(keptOpen = detail.topic.keptOpen) else f }
        }
    }

    fun closeFix() = topicsUi { it.copy(fix = null, choice = null) }

    fun fixStep(step: FixStep) = fix { it.copy(step = step) }

    fun fixName(text: String) = fix { it.copy(name = text.take(MAX_NAME)) }

    fun rename() {
        val f = state.value.topics.fix?.takeIf { !it.busy } ?: return
        val next = f.name.trim()
        if (next.isEmpty() || next == f.ref.name) return
        fix { it.copy(busy = true) }
        actions.act(
            done = { r -> app.getString(R.string.topic_done_rename, nameOf(r, next)) },
            onDone = {
                topicsUi { t ->
                    val page = t.page?.takeIf { it.topic.id == f.ref.id }
                    t.copy(fix = null, page = page?.copy(topic = page.topic.copy(name = next)) ?: t.page)
                }
            },
            onFail = { fix { it.copy(busy = false) } },
        ) { op -> client.renameTopic(f.ref.id, next, op) }
    }

    fun keepOpen() {
        val f = state.value.topics.fix?.takeIf { !it.busy } ?: return
        val on = !f.keptOpen
        fix { it.copy(busy = true) }
        actions.act(
            done = { app.getString(if (on) R.string.topic_done_keep_on else R.string.topic_done_keep_off, f.ref.name) },
            onDone = { fix { it.copy(keptOpen = on, busy = false) } },
            onFail = { fix { it.copy(busy = false) } },
        ) { op -> client.keepTopicOpen(f.ref.id, on, op) }
    }

    fun remove() {
        val f = state.value.topics.fix?.takeIf { !it.busy } ?: return
        fix { it.copy(busy = true) }
        actions.act(
            done = { app.getString(R.string.topic_done_remove, f.ref.name) },
            onDone = {
                closeFix()
                if (state.value.topics.page?.topic?.id == f.ref.id) topics.closeTopic()
            },
            onFail = { fix { it.copy(busy = false) } },
        ) { op -> client.removeTopic(f.ref.id, op) }
    }

    private fun merge(into: TopicRef) {
        val f = state.value.topics.fix?.takeIf { !it.busy } ?: return
        fix { it.copy(busy = true) }
        actions.act(
            done = { app.getString(R.string.topic_done_merge, into.name) },
            onDone = {
                closeFix()
                // The topic that was open is gone: the one it joined opens in its place.
                if (state.value.topics.page?.topic?.id == f.ref.id) topics.openTopic(into, null)
            },
            onFail = { fix { it.copy(busy = false) } },
        ) { op -> client.mergeTopic(f.ref.id, into.id, op) }
    }

    // ---- HQ's suggestion

    fun foldOffer(offer: FoldOffer) {
        actions.act(
            done = { r -> foldedLine(offer.messageIds.size, nameOf(r, offer.name)) },
            onDone = { gone(offer.name) },
        ) { op -> client.foldMessages(offer.messageIds, TopicTarget.Named(offer.name), op) }
    }

    fun declineOffer(offer: FoldOffer) {
        declines.decline(offer.name)
        gone(offer.name)
    }

    private fun gone(name: String) = topicsUi { it.copy(offerGone = it.offerGone + FoldDeclines.key(name)) }

    private companion object {
        const val MAX_NAME = 80
        const val SEARCH_MS = 250L
    }
}
