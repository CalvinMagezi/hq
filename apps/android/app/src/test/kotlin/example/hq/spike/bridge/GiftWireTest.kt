package example.hq.spike.bridge

import example.hq.spike.ui.firstrun.FirstRunLogic
import example.hq.spike.ui.firstrun.GiftWords
import example.hq.spike.ui.firstrun.Step
import example.hq.spike.ui.pairing.PairLink
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Receiving model access on the phone. Each line is one `hq bridge run` prints (crates/hq-cli/src/commands/bridge_provision.rs). */
class GiftWireTest {
    private val now = 1_000_000L
    private fun fold(vararg events: BridgeEvent, from: BridgeState = BridgeState(running = true)) =
        events.fold(from) { s, e -> BridgeReducer.reduce(s, e, now) }

    private val given = """{"event":"provision_given","from":"Aunt's laptop","provider":"openrouter","credential":"OPENROUTER_API_KEY","key":"sk-or-v1-gift","model":"x/given"}"""

    @Test fun theCommandsAreTheOnesHqReads() {
        val receive = JSONObject(BridgeWire.provisionReceive("hqpair://ticket/abc"))
        assertEquals("provision_receive", receive.getString("cmd"))
        assertEquals("hqpair://ticket/abc", receive.getString("link"))
        assertEquals("provision_saved", JSONObject(BridgeWire.provisionSaved()).getString("cmd"))
    }

    @Test fun theGivenKeyIsReadButNeverPrinted() {
        val e = BridgeWire.parse(given) as BridgeEvent.ProvisionGiven
        assertEquals("sk-or-v1-gift", e.key)
        assertEquals("OPENROUTER_API_KEY", e.credential)
        assertEquals("x/given", e.model)
        assertFalse(e.toString().contains("sk-or-v1-gift"))
        val noModel = BridgeWire.parse(given.replace(""","model":"x/given"""", "")) as BridgeEvent.ProvisionGiven
        assertEquals(null, noModel.model)
    }

    @Test fun aGiftGoesFromDigitsToDoneAndTheStateNeverHoldsTheKey() {
        val digits = fold(BridgeWire.parse("""{"event":"provision_digits","value":"123456"}""")!!)
        assertEquals(GiftState.ShowDigits("123456"), digits.gift)
        val checking = fold(BridgeWire.parse("""{"event":"provision_checking","from":"Aunt's laptop"}""")!!, from = digits)
        assertEquals(GiftState.Checking("Aunt's laptop"), checking.gift)
        val saving = fold(BridgeWire.parse(given)!!, from = checking)
        assertEquals(GiftState.Saving("Aunt's laptop"), saving.gift)
        assertFalse(saving.toString().contains("sk-or-v1-gift"))
        val done = fold(BridgeWire.parse("""{"event":"provision_done","model":"x/given"}""")!!, from = saving)
        assertEquals(GiftState.Done("Aunt's laptop", "x/given"), done.gift)
    }

    @Test fun failuresKeepTheirReasonAndAStoppedBridgeEndsAGiftInFlight() {
        val failed = fold(BridgeWire.parse("""{"event":"provision_failed","reason":"unreachable","why":"timed out"}""")!!)
        assertEquals(GiftState.Failed(GiftFailure.Unreachable, "timed out"), failed.gift)
        assertEquals(GiftFailure.Other, GiftFailure.of("something new"))
        val stopped = BridgeReducer.stopped(fold(BridgeEvent.ProvisionDigits("123456")))
        assertTrue((stopped.gift as GiftState.Failed).reason == GiftFailure.Stopped)
        // A model that could not be written still leaves a sealed, working key.
        val saving = fold(BridgeEvent.ProvisionChecking("A"), BridgeWire.parse(given)!!)
        val noModel = fold(BridgeEvent.Failed("provision_saved", "disk full"), from = saving)
        assertEquals(GiftState.Done("Aunt's laptop", ""), noModel.gift)
    }

    @Test fun aGiftCodeIsToldApartFromAPairingCode() {
        val gift = "hqpair://ticket/eyJ2IjozLCJrIjoicHJvdmlzaW9uIiwiaWQiOiJhYiIsImNvZGUiOiJDRCIsInByb3RvIjpbM119"
        val pair = "hqpair://ticket/eyJ2IjozLCJrIjoicGFpciIsImlkIjoiYWIiLCJjb2RlIjoiQ0QiLCJwcm90byI6WzNdfQ"
        assertTrue(PairLink.isGift(PairLink.accept(gift)!!))
        assertFalse(PairLink.isGift(PairLink.accept(pair)!!))
        assertFalse(PairLink.isGift("hqpair://ticket/not-base64-json-at-all"))
    }

    @Test fun theGiftScreenSitsBetweenModelAndStart() {
        assertEquals(Step.Start, FirstRunLogic.next(Step.Gift))
        assertEquals(Step.Model, FirstRunLogic.back(Step.Gift))
        assertEquals(Step.Gift, FirstRunLogic.decide(done = false, saved = Step.Gift, hasModelKey = false, heardHqBefore = false))
    }

    @Test fun theWordsArePlain() {
        assertEquals("123 456", GiftWords.spaced("123456"))
        for (reason in GiftFailure.entries) assertTrue(GiftWords.failed(reason).isNotBlank())
        assertTrue(GiftWords.model("").contains("low-cost"))
        assertEquals(setOf("OPENROUTER_API_KEY", "ANTHROPIC_API_KEY", "GEMINI_API_KEY"), GiftCredentials.NAMES)
    }
}
