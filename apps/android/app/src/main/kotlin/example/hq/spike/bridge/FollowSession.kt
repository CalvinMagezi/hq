package example.hq.spike.bridge

/**
 * The sign-in and loopback port of another paired phone's HQ while this phone shows it, in memory only: the token is never
 * written to disk here, never put in [BridgeState] and never logged. Empty when this phone shows its own HQ. The web view reads
 * it; the bridge fills it each time it starts, so a restart of either asks the hub again.
 */
object FollowSession {
    @Volatile private var port: Int = 0
    @Volatile private var token: String = ""

    fun set(port: Int, token: String) {
        this.port = port
        this.token = token
    }

    fun clear() = set(0, "")

    /** The address of the hub's web app on this phone, or null while this phone shows its own HQ. */
    fun origin(): String? = port.takeIf { it in 1..65535 }?.let { "http://127.0.0.1:$it" }

    /** The hub's web sign-in, or null while this phone shows its own HQ. */
    fun token(): String? = token.takeIf { it.isNotEmpty() }
}
