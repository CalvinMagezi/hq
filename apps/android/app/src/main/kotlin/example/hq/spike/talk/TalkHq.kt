package example.hq.spike.talk

import android.content.Context
import example.hq.spike.ShownHq
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqServices
import example.hq.spike.data.HqUnavailable
import example.hq.spike.share.FollowedShare
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch

/**
 * The HQ a talk is held with: this device's own, or, while this device shows another device's HQ, that one. This device still does
 * the hearing and the speaking. Nothing falls back to its own HQ: the talk would be with an HQ that is not on the screen.
 */
internal object TalkHq {
    fun dial(app: Context, callee: TalkCallee): TalkCall {
        val far = ShownHq.target(app) ?: return TalkSocket(HqServices.get(app).client, callee)
        return FarCall({ FollowedShare.client(app, far) }, callee)
    }

    /** For what is asked beside a talk: the model choice, and forgetting it. */
    suspend fun client(c: Context): HqClient {
        val far = ShownHq.target(c) ?: return HqServices.get(c.applicationContext).client
        return FollowedShare.client(c, far) ?: throw HqUnavailable("the other device's HQ does not answer")
    }
}

/** The refusal shown when the other device's HQ cannot be reached. */
internal const val NO_FAR_HQ = "no_far_hq"

/**
 * A call that can be hung up before it is made: the link to the other device may still be coming up. [connect] gives null when it
 * does not. A line that was never answered is said to be the other device's, not this one's.
 */
internal class FarCall(
    connect: suspend () -> HqClient?,
    callee: TalkCallee,
    scope: CoroutineScope = CoroutineScope(Dispatchers.IO),
    open: (HqClient, TalkCallee) -> TalkCall = ::TalkSocket,
) : TalkCall {
    private var call: TalkCall? = null
    private var closed = false

    init {
        val answered = AtomicBoolean()
        val far = object : TalkCallee {
            override fun line(text: String) {
                answered.set(true)
                callee.line(text)
            }

            override fun lost(status: Int) {
                if (status == 0 && !answered.get()) callee.line("""{"no":"$NO_FAR_HQ"}""") else callee.lost(status)
            }
        }
        scope.launch {
            val client = connect() ?: return@launch far.lost(0)
            // Held while it opens, so what HQ is told on its first line is not dropped before [call] is set.
            synchronized(this@FarCall) { if (!closed) call = open(client, far) }
        }
    }

    @Synchronized
    override fun send(line: String) {
        call?.send(line)
    }

    @Synchronized
    override fun close() {
        closed = true
        call?.close()
    }
}
