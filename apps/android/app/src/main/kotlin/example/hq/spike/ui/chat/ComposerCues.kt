package example.hq.spike.ui.chat

/** When the message box acts on the counters the view model keeps. Pure, so the rules are tested without a phone. */
object ComposerCues {
    /** A link or a tap asked for the cursor and the box has not yet answered: [asked] is ahead of [served]. */
    fun focusDue(asked: Int, served: Int): Boolean = asked > served

    /** A message went out from this box while it was on screen: the count moved since the box came up. */
    fun sentSince(whenShown: Int, now: Int): Boolean = now != whenShown
}
