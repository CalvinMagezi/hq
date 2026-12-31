package example.hq.spike.talk

import example.hq.spike.data.HqClient
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import org.junit.Assert.assertEquals
import org.junit.Test

/** A talk with the HQ on another device, which may not be reachable yet. */
class FarCallTest {
    private val told = mutableListOf<String>()
    private val sent = mutableListOf<String>()
    private var closed = 0
    private var opened = 0
    private lateinit var far: TalkCallee

    private val phone = object : TalkCallee {
        override fun line(text: String) { told += text }
        override fun lost(status: Int) { told += "lost $status" }
    }

    private fun call(link: CompletableDeferred<HqClient?>) = FarCall({ link.await() }, phone, CoroutineScope(Dispatchers.Unconfined)) { _, callee ->
        opened++
        far = callee
        object : TalkCall {
            override fun send(line: String) { sent += line }
            override fun close() { closed++ }
        }
    }

    private val client = HqClient(token = { "t" }, base = "http://127.0.0.1:1")

    @Test fun theLineGoesThroughOnceTheLinkIsUp() {
        val link = CompletableDeferred<HqClient?>()
        val call = call(link)
        assertEquals(0, opened)
        link.complete(client)
        call.send("heard")
        far.line("""{"on":"t1"}""")
        far.lost(0)
        assertEquals(listOf("heard"), sent)
        // A line that broke after HQ answered is a talk that broke off, as on the phone itself.
        assertEquals(listOf("""{"on":"t1"}""", "lost 0"), told)
    }

    @Test fun aLinkThatNeverComesUpIsSaidToBeTheOtherDevices() {
        // Not CompletableDeferred(null), which reads as "no parent job" and never completes.
        call(CompletableDeferred<HqClient?>().apply { complete(null) })
        assertEquals(listOf("""{"no":"no_far_hq"}"""), told)
        assertEquals(TalkLine.No(NO_FAR_HQ), TalkWire.read(told.single()))
    }

    @Test fun anHqThatRefusesKeepsItsOwnAnswer() {
        call(CompletableDeferred(client))
        far.lost(404)
        assertEquals(listOf("lost 404"), told)
    }

    @Test fun hungUpBeforeTheLinkCameUpItIsNeverDialled() {
        val link = CompletableDeferred<HqClient?>()
        call(link).close()
        link.complete(client)
        assertEquals(0, opened)
    }
}
