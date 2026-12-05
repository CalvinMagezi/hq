package example.hq.spike.ui.chat

import example.hq.spike.data.Instants
import example.hq.spike.data.TopicItem
import java.time.Instant
import java.time.ZoneId

/**
 * The conversation list when topics are on: the server's mixed list (docs/TOPICS_CONTRACT.md section 3) with the messages swapped for the
 * phone's own copies, so a star, a send in flight or a reply still being saved shows at once. Pure, so every shape is tested without a phone.
 */
object TopicItems {
    /**
     * Oldest first. [items] empty means the flat chat, which is today's list exactly. Otherwise runs of messages go through the work-row
     * grouping on their own, a card or a header ends a run, a day label sits above the first card or group of a day, and messages the
     * list does not hold yet (the question just sent, the reply that just finished) follow at the end.
     */
    fun build(messages: List<UiMessage>, items: List<TopicItem>, zone: ZoneId = ZoneId.systemDefault(), folds: AwayFolds? = null): List<ChatItem> {
        if (items.isEmpty()) return WorkRows.build(messages)
        val byId = messages.associateBy { it.id }
        val held = HashSet<String>()
        val out = mutableListOf<ChatItem>()
        val run = mutableListOf<UiMessage>()
        fun flush() {
            if (run.isNotEmpty()) out += WorkRows.build(run.toList())
            run.clear()
        }
        var lastDay: java.time.LocalDate? = null
        val seen = HashSet<String>()
        for (item in items) {
            if (!seen.add(item.itemId)) continue
            if (item is TopicItem.Msg) {
                held += item.message.id
                byId[item.message.id]?.let { run += it }
                continue
            }
            flush()
            if (item is TopicItem.Card || item is TopicItem.Group) {
                val day = at(item)?.let { Instants.parse(it) }?.atZone(zone)?.toLocalDate()
                if (day != null && day != lastDay) out += ChatItem.Day("day:${item.itemId}", at(item).orEmpty())
                if (day != null) lastDay = day
            }
            out += ChatItem.Topic(item)
            // The fold line of a return stands right under the newest card folded while the owner was away.
            if (folds != null && item.itemId == folds.afterItem) out += ChatItem.Fold(folds)
        }
        messages.filter { it.id !in held }.forEach { run += it }
        flush()
        return out
    }

    /** The time an item stands at: a card at its last activity, a group at its newest member. */
    fun at(item: TopicItem): String? = when (item) {
        is TopicItem.Card -> item.lastActivityAt
        is TopicItem.Group -> item.lastAt
        is TopicItem.Marker -> item.at
        is TopicItem.TagHeader -> item.at
        is TopicItem.Msg -> item.message.createdAt
    }.takeIf { it.isNotBlank() }

    /** Whether a card or marker is the item that shows message [id]: its first or last message (the ends are all the item says). */
    fun stands(item: TopicItem, id: String): Boolean = when (item) {
        is TopicItem.Card -> item.firstMessageId == id || item.lastMessageId == id
        is TopicItem.Marker -> item.firstMessageId == id || item.lastMessageId == id
        else -> false
    }

    /** The position of the item with this server `item_id` (`card:f1`, `marker:f1`, `m:<message id>`), or -1. A message id is found as a bubble or inside a row. */
    fun indexOfItem(list: List<ChatItem>, itemId: String): Int {
        if (itemId.startsWith("m:")) return WorkRows.indexOfMessage(list, itemId.removePrefix("m:"))
        return list.indexOfFirst { it is ChatItem.Topic && it.item.itemId == itemId }
    }

    /** Merges an older page above what is held; an item already held keeps its place (a page may overlap by a card). */
    fun prepend(older: List<TopicItem>, held: List<TopicItem>): List<TopicItem> {
        val have = held.mapTo(HashSet<String>()) { it.itemId }
        return older.filter { it.itemId !in have } + held
    }

    /** Merges a newer page below what is held. */
    fun append(held: List<TopicItem>, newer: List<TopicItem>): List<TopicItem> {
        val have = held.mapTo(HashSet<String>()) { it.itemId }
        return held + newer.filter { it.itemId !in have }
    }

    /** Folded after the owner left: the cards whose fold is newer than [leftAt] (epoch ms). */
    fun foldedSince(items: List<TopicItem>, leftAt: Long): List<TopicItem.Card> =
        items.filterIsInstance<TopicItem.Card>().filter { (Instants.parse(it.foldedAt)?.toEpochMilli() ?: 0L) > leftAt }
}
