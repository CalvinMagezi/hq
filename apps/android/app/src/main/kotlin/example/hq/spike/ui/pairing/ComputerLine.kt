package example.hq.spike.ui.pairing

/**
 * The one line that adds a computer: it installs HQ there and joins this phone's HQ with the link in it. The computer then
 * shows six digits, typed here. It carries the one-time code, so it is shown and sent by the owner and never logged.
 */
object ComputerLine {
    const val BUTTON = "Add a computer"
    const val SCREEN_TITLE = "Add a computer"
    const val HOW = "Send this line to the computer and run it in its terminal. It installs HQ, then shows six digits. Type them here."
    const val HOW_WINDOWS = "Send this line to the computer and paste it into PowerShell. It sets up HQ, then shows six digits. Type them here."
    const val SYSTEMS = "For a Mac or Linux computer."
    const val SYSTEMS_WINDOWS = "A new PC may restart to set up Linux. It then carries on and asks for a new line from here."
    const val TO_WINDOWS = "It runs Windows"
    const val TO_UNIX = "It is a Mac or Linux computer"
    const val REACH = "A computer you add starts limited: it can run helpers and send you text, but it can't open your HQ. To give it full access, go to Settings, then Computers and tools."
    const val COPY = "Copy the line"
    const val SEND = "Send the line"
    const val OR_SCAN = "That sends one line, which installs HQ there and joins it. With the computer in front of you, you can scan its code instead:"
    /** [countdown] is what is left, as "29:10"; a bare number under the buttons did not say what it counted. */
    fun worksFor(countdown: String) = "This line works for $countdown more."

    /** Long enough to send the line to someone and for them to run it on a slow connection. */
    const val TICKET_SECS = 1_800

    private const val INSTALL = "curl -fsSL https://agent-hq.online/install.sh | bash -s --"
    private const val WINDOWS = "& ([scriptblock]::Create((irm https://agent-hq.online/install.ps1))) -Join"
    private val BUILD = Regex("""\d+\.\d+\.\d+-main\.\d+""")

    /**
     * The line for [link]. [version] is this app's: named so that a computer does not start on an older release than the
     * phone. A development build has no such number, and the line then takes the stable release. Null when the link could
     * not sit inside the quotes, which no link of HQ's does. The [windows] line names no release: that installer takes the
     * main channel, the newest there is.
     */
    fun of(link: String, version: String?, windows: Boolean = false): String? {
        if (PairLink.accept(link) != link) return null
        if (windows) return "$WINDOWS '$link'"
        val atLeast = version?.takeIf { BUILD.matches(it) }?.let { " --at-least $it" }.orEmpty()
        return "$INSTALL$atLeast --join '$link'"
    }
}
