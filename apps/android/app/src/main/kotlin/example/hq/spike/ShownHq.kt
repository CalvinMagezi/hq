package example.hq.spike

import android.content.Context
import example.hq.spike.bridge.BridgeSupervisor
import example.hq.spike.bridge.FollowSession

/**
 * The other device's HQ while this one shows it. Its notices are posted here too, with [ID_PREFIX] on their ids, so an answer from
 * the shade goes back to the HQ that asked and never to this device's own.
 */
object ShownHq {
    const val ID_PREFIX = "shown:"

    @JvmStatic
    fun isShown(id: String): Boolean = id.startsWith(ID_PREFIX)

    fun rawId(id: String): String = id.removePrefix(ID_PREFIX)

    /** Whose HQ is shown: the followed device's id, or null while this device shows its own. */
    @JvmStatic
    fun target(c: Context): String? = BridgeSupervisor.followTarget(c)

    /** Its address on this device and the sign-in for it, or null while the link to it is not up. */
    @JvmStatic
    fun link(): Link? {
        val origin = FollowSession.origin() ?: return null
        val token = FollowSession.token() ?: return null
        return Link(origin, token)
    }

    class Link(val base: String, val token: String)
}
