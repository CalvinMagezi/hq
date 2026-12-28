package example.hq.spike.ui.settings

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import example.hq.spike.testing.testWords

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class ModelPickerTest {
    @org.junit.Before fun english() = java.util.Locale.setDefault(java.util.Locale.ENGLISH)

    private val answer = JSONObject(
        """{"active_model":"alpha-1","active_backend":"pick","fetched_at":"2026-12-02T10:00:00Z","stale":false,"note":null,
        "copilot":[
          {"id":"alpha-1","name":"Alpha 1","vendor":"A","context":200000,"million":false,"preview":false,"declared":true,"active":true},
          {"id":"alpha-1-1m","name":"Alpha 1 (1M)","vendor":"A","context":1000000,"million":true,"preview":true,"declared":false,"active":false},
          {"id":"beta-2","name":"Beta 2","vendor":null,"context":null,"million":false,"preview":false,"declared":false,"active":false}],
        "chain":[{"backend":"other","model":"other-model","host":"api.example.com","copilot":false,"active":false}]}""",
    )

    @Test fun theListReadsEveryModelAndServiceAndTheActiveOne() {
        val list = ModelList.parse(answer)
        assertEquals(listOf("alpha-1", "alpha-1-1m", "beta-2"), list.models.map { it.id })
        assertEquals("alpha-1", list.activeModel)
        assertTrue(list.models[0].active)
        assertEquals("other", list.others.single().backend)
        assertFalse(list.isEmpty)
    }

    @Test fun theBackgroundFlagIsReadPerRowAndIsOffWhenHqDoesNotSayIt() {
        val list = ModelList.parse(answer)
        assertTrue(list.models.none { it.background } && list.others.none { it.background })
        val withBackground = JSONObject("""{"active_model":"a","copilot":[{"id":"haiku","name":"Haiku","active":false,"background":true}],"chain":[]}""")
        assertTrue(ModelList.parse(withBackground).models.single().background)
    }

    @Test fun aMissingVendorOrContextStaysNullInsteadOfTheWordNull() {
        val beta = ModelList.parse(answer).models[2]
        assertNull(beta.vendor)
        assertNull(beta.context)
    }

    @Test fun aRefusedPickSaysWhy() {
        val w = testWords()
        assertEquals("HQ could not switch to Beta 2. Nothing changed. HQ said: no seat", ModelWords.failure(w, false, "Beta 2", 400, "no seat"))
        assertEquals("HQ could not switch to Beta 2. Nothing changed.", ModelWords.failure(w, false, "Beta 2", 500, "no seat"))
        assertEquals("HQ could not switch to Beta 2. Nothing changed.", ModelWords.failure(w, false, "Beta 2", 400, null))
    }

    @Test fun theOneMillionVariantsCarryTheirFlag() {
        val list = ModelList.parse(answer)
        assertFalse(list.models[0].million)
        assertTrue(list.models[1].million)
    }

    @Test fun aRowSaysItsContextAndPreview() {
        val list = ModelList.parse(answer)
        assertEquals("200K context", ModelWords.detail(testWords(), list.models[0]))
        assertEquals("1M context · Preview", ModelWords.detail(testWords(), list.models[1]))
        assertEquals("", ModelWords.detail(testWords(), list.models[2]))
        assertEquals("other-model · api.example.com", ModelWords.detail(list.others[0]))
    }

    @Test fun aSwitchIsNamedByItsReadableNameOrFallsBackToTheId() {
        val list = ModelList.parse(answer)
        assertEquals("Alpha 1 (1M)", list.nameOf("alpha-1-1m"))
        assertEquals("other-model", list.nameOf("other"))
        assertEquals("unknown", list.nameOf("unknown"))
    }

    /** A plan model and a Copilot model can share a name: they stay two rows, each naming its service. */
    @Test fun thePlanListsItsOwnModelsAndStandsInForItsChainRow() {
        val list = ModelList.parse(JSONObject("""{"active_model":"gamma-3","copilot":[{"id":"gamma-3","name":"Gamma 3","active":false}],
            "chatgpt":[{"id":"gamma-3","name":"Gamma 3","active":true},{"id":"gamma-4","name":"Gamma 4","active":false}],
            "chain":[{"backend":"chatgpt","model":"gamma-3","host":null,"active":true,"service":"ChatGPT","plan":true},{"backend":"other","model":"other-model","host":"api.example.com","active":false,"service":null,"plan":false}]}"""))
        assertEquals(listOf("chatgpt:gamma-3", "chatgpt:gamma-4"), list.plan.map { it.pickId })
        assertEquals(listOf(true, false), list.plan.map { it.active })
        assertEquals(listOf("other"), list.mainOthers.map { it.backend })
        assertEquals("Gamma 4", list.nameOf("chatgpt:gamma-4"))
        assertEquals("gamma-3 · ChatGPT", ModelWords.detail(list.others[0]))
    }

    @Test fun withNoPlanModelsTheChainRowForItStays() {
        val list = ModelList.parse(JSONObject("""{"copilot":[],"chain":[{"backend":"chatgpt","model":"gamma-3","active":true,"service":"ChatGPT","plan":true}]}"""))
        assertEquals(listOf("chatgpt"), list.mainOthers.map { it.backend })
    }

    @Test fun anAnswerWithNothingInItIsEmptyNotACrash() {
        assertTrue(ModelList.parse(JSONObject("{}")).isEmpty)
    }
}
