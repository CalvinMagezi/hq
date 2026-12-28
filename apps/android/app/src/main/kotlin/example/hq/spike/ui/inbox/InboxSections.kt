package example.hq.spike.ui.inbox

import example.hq.spike.data.Instants

/**
 * Where each card goes. HQ decides (`section` on each item); the fallbacks are for an HQ that does not send it yet. Finished
 * work waiting for a check is never asked for here: it is on the Tasks page.
 */
object InboxSections {
    const val NEEDS = "needs"
    const val AWAY = "away"

    /** True when [c] is stopped until the owner acts. The Inbox, the home screen, the widget and the alerts all ask this. */
    fun asks(c: InboxCard): Boolean =
        c.section == NEEDS || (c.section == null && c.kind != CardKind.Update && c.kind != CardKind.TaskReview && !c.silenced && !c.fromHelpers)

    /** Urgent first (a sign-in before an approval), then the one that has waited longest. */
    fun needs(requests: List<InboxCard>): List<InboxCard> =
        requests.filter(::asks).sortedWith(compareBy({ NEEDS_ORDER.indexOf(it.kind) }, { Instants.parse(it.createdAt) ?: java.time.Instant.MAX }))

    fun alsoWaiting(requests: List<InboxCard>): List<InboxCard> = requests.filter { !asks(it) && it.kind != CardKind.TaskReview && it.section != AWAY }

    fun away(requests: List<InboxCard>, updates: List<InboxCard>, sectioned: Boolean): List<InboxCard> =
        if (sectioned) (updates + requests).filter { it.section == AWAY && it.read != true }.sortedByDescending { it.createdAt }
        else ActivityWords.unread(updates)
}
