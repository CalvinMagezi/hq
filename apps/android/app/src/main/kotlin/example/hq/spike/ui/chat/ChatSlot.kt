package example.hq.spike.ui.chat

import example.hq.spike.data.Offer

/** What the one slot above the composer holds, in priority order: approval, offer, a client-side ask, what HQ says is pending. A brief takes the slot from the pills. */
enum class SlotItem { None, Approval, Offer, LocalOffer, Brief, Now }

/** The three answers to an offer; [wire] is what `POST /api/offers/answer` takes. */
enum class OfferAnswer(val wire: String) { Yes("yes"), NotNow("not_now"), Later("later") }

/** The one line an answered offer leaves in the slot. Yes leaves none: the request is sent or put in the box. */
enum class OfferResult { Later, NotNow }

/** The composer's button on the right; while HQ works and a new message is typed, Stop and Send sit side by side (Send waits it). */
enum class SendKey { Voice, Send, Stop, StopAndSend }

object ChatSlot {
    /**
     * Approval wins over a server offer, that over a client-side ask, that over what HQ says is pending. Never two.
     * While the newest reply is a question waiting on its buttons ([asking]) nothing but an approval takes the slot: two questions at once
     * leave the person guessing which one to answer, and the offer is not lost, it is simply not drawn yet.
     */
    fun pick(hasApproval: Boolean, offered: Offer?, result: OfferResult?, localOffer: LocalOffer? = null, hasNow: Boolean = false, asking: Boolean = false, hasBrief: Boolean = false): SlotItem = when {
        hasApproval -> SlotItem.Approval
        asking -> SlotItem.None
        offered != null || result != null -> SlotItem.Offer
        localOffer != null -> SlotItem.LocalOffer
        hasBrief -> SlotItem.Brief
        hasNow -> SlotItem.Now
        else -> SlotItem.None
    }

    /** Which of Yes, Not now and Later to draw. Later hides once the offer has come back from it, or on an HQ that has no Later. */
    fun answers(offer: Offer, laterSupported: Boolean): List<OfferAnswer> =
        if (laterSupported && !offer.laterUsed) listOf(OfferAnswer.Yes, OfferAnswer.NotNow, OfferAnswer.Later) else listOf(OfferAnswer.Yes, OfferAnswer.NotNow)

    /** An offer from before Later is scheduled with times; that stays for an HQ that cannot do Later. */
    fun schedulable(offer: Offer, laterSupported: Boolean): Boolean = !laterSupported && offer.kind.startsWith("next_")

    /** Voice when there is nothing to send, Send when there is, Stop while HQ works, and Stop with Send when a typed message can wait for the reply. */
    fun sendKey(running: Boolean, draft: String, hasAttachments: Boolean, canQueue: Boolean = false, beside: Boolean = false): SendKey = when {
        // A new job can be files alone: it does not wait to be added to the reply.
        running && canQueue && (draft.isNotBlank() || (beside && hasAttachments)) -> SendKey.StopAndSend
        running -> SendKey.Stop
        draft.isBlank() && !hasAttachments -> SendKey.Voice
        else -> SendKey.Send
    }
}

/**
 * What an HQ's refusal of an offer answer means. A 404 is not a missing feature: it says that reply has no open offer (answered
 * on another device, or expired), so the offer is dropped and never put back. Only 405 and 501 say the route itself is absent.
 */
object OfferFailure {
    enum class Kind { RouteMissing, NoOpenOffer, LaterUsed, BadRequest, Transient }

    private const val BAD_REQUEST = 400
    private const val NOT_FOUND = 404
    private const val NOT_ALLOWED = 405
    private const val CONFLICT = 409
    private const val NOT_IMPLEMENTED = 501

    fun classify(status: Int): Kind = when (status) {
        NOT_ALLOWED, NOT_IMPLEMENTED -> Kind.RouteMissing
        NOT_FOUND -> Kind.NoOpenOffer
        CONFLICT -> Kind.LaterUsed
        BAD_REQUEST -> Kind.BadRequest
        else -> Kind.Transient
    }
}

object SlotLayout {
    /** From this font scale the buttons stack one under another instead of sharing a row. */
    const val STACK_FROM = 1.3f

    fun stacked(fontScale: Float) = fontScale >= STACK_FROM
}
