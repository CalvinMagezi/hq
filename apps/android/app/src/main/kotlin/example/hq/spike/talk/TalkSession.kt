package example.hq.spike.talk

import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import org.json.JSONObject

/** The connection to HQ for one talk. */
interface TalkCall {
    fun send(line: String)
    fun close()
}

/** What the connection brings. [lost] comes once, with the HTTP status when HQ refused it (0 when it was not reached). */
interface TalkCallee {
    fun line(text: String)
    fun lost(status: Int)
}

/** The part of the phone that hears and speaks. */
interface TalkPhone {
    /**
     * Gets ready, waits for [begin], then hears and speaks until [on] turns false, on the calling thread. [engine] is given what
     * takes HQ's commands before the first event is told.
     */
    fun run(on: () -> Boolean, begin: () -> Boolean, engine: (TalkEngine) -> Unit, tell: (TalkEvent) -> Unit)
}

/**
 * One talk at a time. The phone hears and speaks, HQ on this phone runs the talk (`crates/hq-web/src/talk_api/live.rs`) and a
 * computer of the owner's lends the quick model. It outlives the screen, so a talk that is left is still saved.
 */
class TalkSession(private val phone: TalkPhone, private val dial: (TalkCallee) -> TalkCall, private val answered: (Long) -> Unit = {}, private val later: (Long, () -> Unit) -> Unit) {
    private val flow = MutableStateFlow(TalkState())
    val state: StateFlow<TalkState> = flow
    private var going: Going? = null

    /** Whether the microphone may be open. */
    val live: Boolean get() = synchronized(this) { going?.on == true }

    private inner class Going : TalkCallee {
        @Volatile var on = true
        @Volatile var engine: TalkEngine? = null
        @Volatile var call: TalkCall? = null
        private val begun = CountDownLatch(1)

        fun start() {
            Thread({
                try {
                    phone.run({ on }, ::wait, { engine = it }, ::tell)
                } catch (e: TalkFailed) {
                    fail(e.why, e.cause?.javaClass?.simpleName.orEmpty())
                } catch (e: RuntimeException) {
                    fail(TalkTrouble.Parts, e.javaClass.simpleName)
                }
            }, "talk-ears").apply { isDaemon = true }.start()
            call = dial(this)
        }

        /** Holds the microphone closed until HQ has taken the call. */
        private fun wait(): Boolean {
            while (on) if (begun.await(WAIT_STEP_MS, TimeUnit.MILLISECONDS)) return on
            return false
        }

        private fun tell(event: TalkEvent) {
            if (!mine(this)) return
            if (event is TalkEvent.Level) return flow.update { if (it.mood == TalkMood.Listening && !it.muted && it.phase == TalkPhase.On) it.copy(level = event.value) else it }
            if (event is TalkEvent.Sounding) event.waits?.let { answered(it.total) }
            TalkWire.write(event)?.let { call?.send(it.toString()) }
        }

        /** HQ ends the talk when it is told, and saves what was said. Without HQ there is nobody to tell. */
        private fun fail(why: TalkTrouble, detail: String) {
            if (!on) return
            on = false
            if (begun.count == 0L) call?.send(TalkWire.write(TalkEvent.Failed(why, detail)).toString())
            else over(this, "failed", why.wire)
        }

        override fun line(text: String) {
            if (!mine(this)) return
            when (val line = TalkWire.read(text)) {
                is TalkLine.On -> {
                    flow.update { it.copy(id = line.id, cloud = line.cloud) }
                    begun.countDown()
                }
                is TalkLine.No -> over(this, NO + line.why)
                is TalkLine.Do -> {
                    // HQ ends the talk (a goodbye, a long quiet): the microphone closes before anything is summed up.
                    if (line.command == TalkCommand.End) on = false
                    engine?.command(line.command)
                }
                is TalkLine.Show -> {
                    flow.update { it.take(line.shown) }
                    if (flow.value.phase == TalkPhase.Over) done(this)
                }
                null -> Unit
            }
        }

        override fun lost(status: Int) {
            when {
                !mine(this) -> Unit
                // What HQ had when the line broke, it has saved.
                begun.count == 0L -> over(this, BROKE_OFF)
                status == 0 -> over(this, NO + "no_hq")
                else -> over(this, NO + "old_hq")
            }
        }
    }

    fun begin() {
        val talk = synchronized(this) {
            if (going != null) return
            Going().also { going = it }
        }
        flow.value = TalkState(phase = TalkPhase.Opening)
        talk.start()
    }

    /** Ends the talk. The microphone closes now; HQ then sums it up and saves it. */
    fun end() {
        val talk = synchronized(this) { going } ?: return
        talk.on = false
        if (flow.value.phase == TalkPhase.Opening) return over(talk, "nothing")
        flow.update { it.copy(phase = TalkPhase.Closing, partial = "", saying = "", level = 0) }
        act(TalkAct.end())
        later(CLOSING_MS) { over(talk, BROKE_OFF) }
    }

    fun act(act: JSONObject) {
        synchronized(this) { going }?.call?.send(act.toString())
    }

    /** Back to the start, once a talk is over. */
    fun clear() {
        if (synchronized(this) { going } == null) flow.value = TalkState()
    }

    private fun mine(talk: Going) = synchronized(this) { going === talk }

    private fun over(talk: Going, how: String, why: String? = null) {
        if (!mine(talk)) return
        flow.update { it.over(how, why) }
        done(talk)
    }

    private fun done(talk: Going) {
        talk.on = false
        synchronized(this) { if (going === talk) going = null }
        talk.call?.close()
    }

    companion object {
        /** Before the reason a talk did not begin. */
        const val NO = "no:"
        const val BROKE_OFF = "broke_off"
        private const val WAIT_STEP_MS = 100L
        /** HQ writes a short summary with the lent model before it says the talk is saved. */
        private const val CLOSING_MS = 45_000L
    }
}

/** The phone cannot hear or speak. */
class TalkFailed(val why: TalkTrouble, cause: Throwable? = null) : Exception(cause)
