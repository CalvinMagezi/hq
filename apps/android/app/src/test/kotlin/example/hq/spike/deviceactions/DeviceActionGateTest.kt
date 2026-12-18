package example.hq.spike.deviceactions

import example.hq.spike.control.AuditLine
import example.hq.spike.control.ControlGate
import example.hq.spike.control.Rung
import example.hq.spike.data.ChatEvent
import java.time.Instant
import kotlinx.coroutines.runBlocking
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** An action that belongs to a rung runs only while the rung is on, and every run is closed with an outcome. */
class DeviceActionGateTest {
    private class Link : DeviceActionLink {
        val results = mutableListOf<Pair<String, JSONObject>>()
        override suspend fun ack(actionId: String) {}
        override suspend fun result(actionId: String, result: JSONObject) { results += actionId to result }
        override suspend fun pending() = emptyList<ChatEvent.DeviceAction>()
    }

    private class Done : DeviceOutcome {
        override val code get() = "done"
        override fun toJson(): JSONObject = JSONObject().put("v", 1).put("outcome", code)
    }

    private class Module(override val rung: Rung?, val fail: Boolean = false) : DeviceActionModule {
        override val actions = setOf("mode.set")
        override val wireVersion = 1
        var ran = 0
        override fun run(action: ChatEvent.DeviceAction): DeviceOutcome {
            ran++
            if (fail) error("boom")
            return Done()
        }
    }

    private class Gate(val allow: Boolean) : ControlGate {
        val begun = mutableListOf<String>()
        val ended = mutableListOf<Pair<String, AuditLine.Outcome>>()
        override fun begin(rung: Rung, actionName: String): String? = if (allow) "$actionName.1".also { begun += it } else null
        override fun end(token: String, actionName: String, rung: Rung, outcome: AuditLine.Outcome) { ended += token to outcome }
    }

    private val now = Instant.parse("2026-11-10T00:00:00Z")
    private val action = ChatEvent.DeviceAction("a1", "t1", "mode.set", 1, JSONObject(), "2026-11-10T01:00:00Z")
    private fun handler(link: Link, module: Module, gate: Gate?) = DeviceActionHandler(link, DeviceActionRegistry(listOf(module)), { now }, { }, gate)

    @Test fun anActionOnAnOffRungDoesNotRunAndHqIsToldWhy() = runBlocking {
        val link = Link()
        val module = Module(Rung.Switches)
        handler(link, module, Gate(allow = false)).handle(action)
        assertEquals(0, module.ran)
        assertEquals("control_off", link.results.single().second.getString("outcome"))
    }

    @Test fun anActionOnAnOnRungRunsAndIsClosed() = runBlocking {
        val link = Link()
        val module = Module(Rung.Switches)
        val gate = Gate(allow = true)
        handler(link, module, gate).handle(action)
        assertEquals(1, module.ran)
        assertEquals(listOf("mode.set.1" to AuditLine.Outcome.Ok), gate.ended)
        assertEquals("done", link.results.single().second.getString("outcome"))
    }

    @Test fun aModuleThatThrowsStillClosesTheAction() = runBlocking {
        val gate = Gate(allow = true)
        val h = handler(Link(), Module(Rung.Switches, fail = true), gate)
        try { h.handle(action) } catch (e: IllegalStateException) { assertTrue(e.message == "boom") }
        assertEquals(listOf("mode.set.1" to AuditLine.Outcome.Failed), gate.ended)
    }

    @Test fun aModuleWithNoRungIsNotGated() = runBlocking {
        val link = Link()
        val module = Module(null)
        val gate = Gate(allow = false)
        handler(link, module, gate).handle(action)
        assertEquals(1, module.ran)
        assertTrue(gate.begun.isEmpty() && gate.ended.isEmpty())
    }
}
