package example.hq.spike.ui.pairing

/**
 * The one line that adds a computer: it installs HQ there and joins this phone's HQ with the link in it. The computer then
 * shows six digits, typed here. It carries the one-time code, so it is shown and sent by the owner and never logged.
 */
object ComputerLine {
    const val BUTTON = "Add a computer"
    const val SCREEN_TITLE = "Add a computer"
    const val HOW = "Send this line to the computer and run it in its terminal. It installs HQ, then shows six digits. Type them here."
    const val SYSTEMS = "For a Mac or Linux computer. On Windows, run it inside Ubuntu (WSL)."
    const val REACH = "A computer you add can use your whole HQ until you remove it."
    const val COPY = "Copy the line"
    const val SEND = "Send the line"
    const val OR_SCAN = "That sends one line, which installs HQ there and joins it. With the computer in front of you, you can scan its code instead:"
    /** Long enough to send the line to someone and for them to run it on a slow connection. */
    const val TICKET_SECS = 1_800

    private const val INSTALL = "curl -fsSL https://agent-hq.online/install.sh | bash -s --"
    private val BUILD = Regex("""\d+\.\d+\.\d+-main\.\d+""")

    /**
     * The line for [link]. [version] is this app's: named so that a computer does not start on an older release than the
     * phone. A development build has no such number, and the line then takes the stable release. Null when the link could
     * not sit inside the quotes, which no link of HQ's does.
     */
    fun of(link: String, version: String?): String? {
        if (PairLink.accept(link) != link) return null
        val atLeast = version?.takeIf { BUILD.matches(it) }?.let { " --at-least $it" }.orEmpty()
        return "$INSTALL$atLeast --join '$link'"
    }
}
