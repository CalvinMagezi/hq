package example.hq.spike.ui.pairing

/** What the Scan screen should tell the person, from what it knows. Pure, so each case is tested. */
enum class ScanCue {
    /** The camera question is on screen. */
    Asking,
    /** The camera was refused: the way forward is the phone's own settings, or pasting the link. */
    Denied,
    /** The camera is allowed but did not start (another app holds it, or there is none). */
    CameraFailed,
    /** The camera is running and nothing has been read yet. */
    Looking,
    /** The camera has run for a while and read nothing. */
    NothingRead,
}

object ScanCues {
    /** How long the camera runs without a read before the screen offers another way. */
    const val SLOW_AFTER_MS = 15_000L

    fun of(granted: Boolean, asked: Boolean, cameraFailed: Boolean, waitedLong: Boolean): ScanCue = when {
        !granted && asked -> ScanCue.Denied
        !granted -> ScanCue.Asking
        cameraFailed -> ScanCue.CameraFailed
        waitedLong -> ScanCue.NothingRead
        else -> ScanCue.Looking
    }
}
