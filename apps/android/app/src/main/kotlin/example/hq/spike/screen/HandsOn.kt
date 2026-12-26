package example.hq.spike.screen

/**
 * The person holding the phone comes first. While HQ has been working, a touch that is not one of HQ's own gestures means they
 * are using it, and HQ's taps and typing are refused until they have left it alone for a while.
 */
class HandsOn(private val now: () -> Long) {
    private var hqStepped = NEVER
    private var touched = NEVER
    private var gestures = 0
    private var ownUntil = NEVER
    private var pressedStop = NEVER

    @Synchronized fun hqStep() { hqStepped = now() }

    @Synchronized fun gestureStarts() { gestures++ }

    /** A gesture's own touch can be reported just after it ends. */
    @Synchronized fun gestureEnds() {
        gestures--
        ownUntil = now() + SETTLE_MS
    }

    @Synchronized fun touch() {
        val at = now()
        if (gestures == 0 && at >= ownUntil && at - hqStepped < REMEMBER_MS) touched = at
    }

    @Synchronized fun taken(): Boolean = now() - touched < HOLD_OFF_MS

    /** The person pressed Stop: HQ is kept off, looking included, for as long as after a touch. */
    @Synchronized fun stop() { pressedStop = now() }

    @Synchronized fun stopped(): Boolean = now() - pressedStop < HOLD_OFF_MS

    companion object {
        private const val NEVER = Long.MIN_VALUE / 2
        private const val SETTLE_MS = 500L
        /** How long after HQ's last step a touch still counts, and how long the phone is watched for one. */
        const val REMEMBER_MS = 5 * 60_000L
        /** How long HQ stays away after the person's last touch. */
        const val HOLD_OFF_MS = 60_000L
    }
}
