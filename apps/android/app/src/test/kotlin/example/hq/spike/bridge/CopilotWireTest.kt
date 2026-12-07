package example.hq.spike.bridge

import example.hq.spike.KeyVault
import example.hq.spike.ui.firstrun.CopilotLogic
import example.hq.spike.ui.firstrun.CopilotWords
import example.hq.spike.ui.firstrun.FirstRunLogic
import example.hq.spike.ui.firstrun.KeyNames
import example.hq.spike.ui.firstrun.Step
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Connecting GitHub Copilot on the phone. Each line is one `hq bridge run` prints (crates/hq-cli/src/commands/bridge_copilot.rs). */
class CopilotWireTest {
    private val now = 1_000_000L
    private fun fold(vararg events: BridgeEvent, from: BridgeState = BridgeState(running = true)) =
        events.fold(from) { s, e -> BridgeReducer.reduce(s, e, now) }

    private val given = """{"event":"copilot_given","credential":"COPILOT_GITHUB_TOKEN","token":"ghu_secret","host":null,"model":"gpt-x","line":"Signed in as someone (Copilot Business)","plan":"business"}"""

    @Test fun theCommandsAreTheOnesHqReads() {
        val plain = JSONObject(BridgeWire.copilotSignin())
        assertEquals("copilot_signin", plain.getString("cmd"))
        assertFalse(plain.has("host"))
        assertFalse(JSONObject(BridgeWire.copilotSignin("  ")).has("host"))
        assertEquals("acme.ghe.com", JSONObject(BridgeWire.copilotSignin(" acme.ghe.com ")).getString("host"))
        assertEquals("copilot_saved", JSONObject(BridgeWire.copilotSaved()).getString("cmd"))
        assertEquals("copilot_cancel", JSONObject(BridgeWire.copilotCancel()).getString("cmd"))
    }

    @Test fun theTokenIsReadButNeverPrinted() {
        val e = BridgeWire.parse(given) as BridgeEvent.CopilotGiven
        assertEquals("ghu_secret", e.token)
        assertEquals(CopilotCredentials.NAME, e.credential)
        assertNull(e.host)
        assertFalse(e.toString().contains("ghu_secret"))
        val company = BridgeWire.parse(given.replace(""""host":null""", """"host":"acme.ghe.com"""")) as BridgeEvent.CopilotGiven
        assertEquals("acme.ghe.com", company.host)
    }

    @Test fun aSignInGoesFromCodeToDoneAndTheStateNeverHoldsTheToken() {
        val code = fold(BridgeWire.parse("""{"event":"copilot_code","user_code":"ABCD-1234","verification_uri":"https://github.com/login/device","expires_in":900}""")!!)
        assertEquals(CopilotState.Code("ABCD-1234", "https://github.com/login/device", now + 900_000L), code.copilot)
        val checking = fold(BridgeEvent.CopilotChecking, from = code)
        assertEquals(CopilotState.Checking, checking.copilot)
        val saving = fold(BridgeWire.parse(given)!!, from = checking)
        assertEquals(CopilotState.Saving("Signed in as someone (Copilot Business)", "gpt-x"), saving.copilot)
        assertFalse(saving.toString().contains("ghu_secret"))
        val done = fold(BridgeWire.parse("""{"event":"copilot_done","model":"gpt-x","changed_model":true}""")!!, from = saving)
        assertEquals(CopilotState.Done("Signed in as someone (Copilot Business)", "gpt-x"), done.copilot)
    }

    @Test fun aFailureKeepsHqsOwnWordsAndTheNextStep() {
        val failed = fold(BridgeWire.parse("""{"event":"copilot_failed","reason":"org_blocked","message":"Your organization has Copilot turned off for you.","next":"Ask an admin to allow it."}""")!!)
        assertEquals(CopilotState.Failed("org_blocked", "Your organization has Copilot turned off for you.", "Ask an admin to allow it."), failed.copilot)
        assertTrue((failed.copilot as CopilotState.Failed).next.isNotBlank())
    }

    @Test fun aStoppedBridgeEndsASignInInFlightButNotOneThatFinished() {
        val stopped = BridgeReducer.stopped(fold(BridgeEvent.CopilotChecking))
        assertTrue(stopped.copilot is CopilotState.Failed)
        assertEquals(BridgeReducer.COPILOT_STOPPED, (stopped.copilot as CopilotState.Failed).message)
        val done = CopilotState.Done("x", "m")
        assertEquals(done, BridgeReducer.stopped(BridgeState(running = true, copilot = done)).copilot)
        assertEquals(CopilotState.Idle, BridgeReducer.resetCopilot(BridgeState(copilot = done)).copilot)
    }

    @Test fun aModelThatCouldNotBeWrittenStillLeavesASealedWorkingSignIn() {
        val saving = fold(BridgeEvent.CopilotChecking, BridgeWire.parse(given)!!)
        val noModel = fold(BridgeEvent.Failed("copilot_saved", "disk full"), from = saving)
        assertEquals(CopilotState.Done("Signed in as someone (Copilot Business)", ""), noModel.copilot)
    }

    @Test fun theTokenCountsAsAModelKey() {
        assertTrue(KeyVault.hasModelKey(listOf("COPILOT_GITHUB_TOKEN")))
        assertFalse(KeyVault.hasModelKey(listOf("BRAVE_API_KEY_X")))
        assertTrue(KeyVault.isOnlyModelKey(listOf("COPILOT_GITHUB_TOKEN"), "COPILOT_GITHUB_TOKEN"))
        assertEquals("GitHub Copilot", KeyNames.display("COPILOT_GITHUB_TOKEN"))
    }

    @Test fun theCopilotScreenSitsBetweenModelAndStart() {
        assertEquals(Step.Start, FirstRunLogic.next(Step.Copilot))
        assertEquals(Step.Model, FirstRunLogic.back(Step.Copilot))
        assertEquals(Step.Copilot, FirstRunLogic.decide(done = false, saved = Step.Copilot, hasModelKey = false, heardHqBefore = false))
    }

    @Test fun aRestoredPhoneWithNoSignInGoesToTheModelStep() {
        assertEquals(Step.Model, FirstRunLogic.afterRestore(hasModelKey = false))
        assertEquals(Step.Start, FirstRunLogic.afterRestore(hasModelKey = true))
        assertTrue(CopilotWords.RESTORED_NO_KEY.contains("backup"))
    }

    @Test fun aCompanyAddressIsReducedToTheBareHost() {
        assertNull(CopilotLogic.host(""))
        assertNull(CopilotLogic.host("   "))
        assertEquals("acme.ghe.com", CopilotLogic.host("acme.ghe.com"))
        assertEquals("acme.ghe.com", CopilotLogic.host(" https://Acme.GHE.com/ "))
        assertEquals("acme.ghe.com", CopilotLogic.host("http://acme.ghe.com/some/path"))
    }

    @Test fun theCountdownNeverGoesNegative() {
        assertEquals("15:00", CopilotLogic.countdown(900_000L, 0L))
        assertEquals("0:01", CopilotLogic.countdown(1_000L, 1L))
        assertEquals("0:00", CopilotLogic.countdown(10L, 5_000L))
        assertEquals("7:05", CopilotLogic.countdown(425_000L, 0L))
    }

    @Test fun onlyAnAddressRefusalOpensTheAddressField() {
        assertTrue(CopilotLogic.showsAddress("bad_host"))
        assertFalse(CopilotLogic.showsAddress("no_seat"))
        assertFalse(CopilotLogic.showsAddress(null))
    }

    @Test fun onlyTheSealingMomentLocksTheScreen() {
        assertTrue(CopilotLogic.lockedFor(CopilotState.Saving("l", "m")))
        for (s in listOf(CopilotState.Idle, CopilotState.Starting, CopilotState.Checking, CopilotState.Code("c", "u", 1L))) assertFalse(CopilotLogic.lockedFor(s))
    }
}
