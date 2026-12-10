package example.hq.spike.ui.chat

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SettingsCardsTest {
    private val model = """{"id":"model","title":"Model","more":"hq://settings/keys","note":"Showing the last list HQ saved",
        "rows":[{"key":"model","label":"Model","detail":"Now: Sonnet","value":"beta",
          "control":{"type":"choice","options":[{"value":"beta","label":"Beta"},{"value":"alpha","label":"Alpha"}]}}]}"""

    private val topics = """{"id":"topics","title":"Topics","more":"hq://settings/topics","rows":[
        {"key":"topics.enabled","label":"Topics","value":true,"control":{"type":"switch"}},
        {"key":"topics.fold_after_minutes","label":"Fold after","value":60,"control":{"type":"stepper","min":5,"max":1440,"step":15,"unit":"minutes"}}]}"""

    @Test fun readsAChoiceCardWithItsNoteAndLink() {
        val card = SettingsCards.parse(JSONObject(model))!!
        assertEquals("model", card.id)
        assertEquals("Showing the last list HQ saved", card.note)
        assertEquals("hq://settings/keys", card.more)
        val row = card.rows.single()
        assertEquals("beta", row.value)
        assertEquals(listOf("beta", "alpha"), (row.control as CardControl.Choice).options.map { it.value })
        assertFalse(SettingsCards.staysOpen(card))
    }

    @Test fun readsSwitchAndStepperRowsWithTheirValues() {
        val card = SettingsCards.parse(JSONObject(topics))!!
        assertEquals(true, card.rows[0].value)
        assertEquals(CardControl.Switch, card.rows[0].control)
        val stepper = card.rows[1].control as CardControl.Stepper
        assertEquals(60, card.rows[1].value)
        assertEquals(15, stepper.step)
        assertTrue(SettingsCards.staysOpen(card))
    }

    @Test fun aStepperMovesByItsStepAndStopsAtTheEnds() {
        val c = CardControl.Stepper(5, 90, 15, "minutes")
        assertEquals(75, SettingsCards.stepped(c, 60, true))
        assertEquals(45, SettingsCards.stepped(c, 60, false))
        assertEquals(90, SettingsCards.stepped(c, 80, true))
        assertEquals(5, SettingsCards.stepped(c, 10, false))
        assertFalse(SettingsCards.canStep(c, 90, true))
        assertFalse(SettingsCards.canStep(c, 5, false))
        assertTrue(SettingsCards.canStep(c, 60, true))
    }

    @Test fun aRowWithNoUsableControlIsLeftOutAndACardWithNoRowsIsNotDrawn() {
        val odd = """{"id":"memory","title":"Memory","more":"hq://settings/memory","rows":[
            {"key":"a","label":"A","value":true,"control":{"type":"dial"}},
            {"key":"b","label":"B","value":"x","control":{"type":"choice","options":[]}},
            {"key":"c","label":"C","value":true,"control":{"type":"switch"}}]}"""
        assertEquals(listOf("c"), SettingsCards.parse(JSONObject(odd))!!.rows.map { it.key })
        assertNull(SettingsCards.parse(JSONObject("""{"id":"memory","title":"M","rows":[]}""")))
        // No rows but a note is still a card: the spending card when no limit is set.
        val bare = SettingsCards.parse(JSONObject("""{"id":"spending","title":"S","note":"No limit is set.","rows":[]}"""))!!
        assertEquals(emptyList<String>(), bare.rows.map { it.key })
        assertEquals("No limit is set.", bare.note)
        assertNull(SettingsCards.parse(JSONObject("""{"id":"Bad Id","title":"M","rows":[{"key":"c","label":"C","value":true,"control":{"type":"switch"}}]}""")))
        assertNull(SettingsCards.parse(null))
    }

    @Test fun anAnswerCarriesTheCardTheSummaryAndTheUndo() {
        val answer = JSONObject(
            """{"summary":"Model: Sonnet","card":$model,"undo":{"key":"model","value":"alpha","expect":"beta"}}""",
        )
        val applied = SettingsCards.parseApplied(answer)!!
        assertEquals("Model: Sonnet", applied.summary)
        assertEquals(CardUndo("model", "alpha", "beta"), applied.undo)
        val none = SettingsCards.parseApplied(JSONObject("""{"summary":"x","card":$model}"""))!!
        assertNull(none.undo)
        assertNull(SettingsCards.parseApplied(JSONObject("""{"summary":"x"}""")))
    }

    @Test fun aTapAsksForOneRowAndOneValueAndSaysWhatItBelievedTheRowHeld() {
        val body = SettingsCards.changeBody("topics.enabled", false, true)
        assertEquals("topics.enabled", body.getString("key"))
        assertEquals(false, body.getBoolean("value"))
        assertEquals(true, body.getBoolean("expect"))
        assertFalse(SettingsCards.changeBody("k", "v", null).has("expect"))
        assertEquals("/api/settings/cards/model", SettingsCards.path("model"))
    }

    @Test fun onlyShortLowercaseIdsFromTheReplyAreKeptAndAtMostThree() {
        val ids = SettingsCards.idsFrom(JSONArray("""["model","switches","model","../etc","Memory","topics","notifications"]"""))
        assertEquals(listOf("model", "switches", "topics"), ids)
        assertEquals(emptyList<String>(), SettingsCards.idsFrom(null))
        assertEquals(emptyList<String>(), SettingsCards.idsFrom(JSONArray("""[1,null,{"a":1}]""")))
    }

    @Test fun aCardOpensASettingsPageAndNothingElse() {
        assertTrue(SettingsCards.openable("hq://settings/memory"))
        assertFalse(SettingsCards.openable("https://example.com"))
        assertFalse(SettingsCards.openable("hq://vault/x"))
        assertFalse(SettingsCards.openable(""))
    }
}
