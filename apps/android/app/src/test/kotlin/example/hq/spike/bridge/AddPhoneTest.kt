package example.hq.spike.bridge

import example.hq.spike.ui.pairing.PairingWords
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Adding a phone with one confirm. Each line is one `hq bridge run` prints (crates/hq-cli/src/commands/bridge_control.rs). */
class AddPhoneTest {
    private val now = 1_000_000L
    private val hub = "ab".repeat(32)
    private fun fold(vararg events: BridgeEvent, from: BridgeState = BridgeState(running = true)) =
        events.fold(from) { s, e -> BridgeReducer.reduce(s, e, now) }

    @Test fun anAddPhoneCodeIsAskedForAndAnOrdinaryOneIsNot() {
        assertTrue(JSONObject(BridgeWire.open(60, show = true)).getBoolean("show"))
        assertFalse(JSONObject(BridgeWire.open(60)).has("show"))
    }

    @Test fun theAskForTheHubWaitsOnlyWhenToldTo() {
        assertEquals(90, JSONObject(BridgeWire.followRequest(hub, 90)).getInt("wait_secs"))
        assertFalse(JSONObject(BridgeWire.followRequest(hub)).has("wait_secs"))
    }

    @Test fun theTicketAndTheDigitsAndTheJoinSayWhetherAPhoneIsBeingAdded() {
        assertEquals(true, (BridgeWire.parse("""{"event":"ticket","link":"hqpair://ticket/abc","expires_in_secs":60,"show":true}""") as BridgeEvent.Ticket).show)
        assertEquals(false, (BridgeWire.parse("""{"event":"ticket","link":"hqpair://ticket/abc","expires_in_secs":60}""") as BridgeEvent.Ticket).show)
        assertEquals(BridgeEvent.Digits("123456", true), BridgeWire.parse("""{"event":"digits","value":"123456","show":true}"""))
        assertEquals(BridgeEvent.Digits("123456"), BridgeWire.parse("""{"event":"digits","value":"123456"}"""))
        assertEquals(BridgeEvent.Joined(hub, "Desk", true), BridgeWire.parse("""{"event":"joined","id":"$hub","name":"Desk","show":true}"""))
        assertEquals(BridgeEvent.Joined(hub, "Desk"), BridgeWire.parse("""{"event":"joined","id":"$hub","name":"Desk"}"""))
    }

    @Test fun theEndOfAnAddPhoneTicketSaysWhetherThePhoneWasLetShowThisHq() {
        assertEquals(BridgeEvent.TicketClosed(true, true), BridgeWire.parse("""{"event":"ticket_closed","paired":true,"show":true}"""))
        assertEquals(BridgeEvent.TicketClosed(true, false, "at most 3 phones"), BridgeWire.parse("""{"event":"ticket_closed","paired":true,"show":false,"show_why":"at most 3 phones"}"""))
        assertEquals(BridgeEvent.TicketClosed(true), BridgeWire.parse("""{"event":"ticket_closed","paired":true}"""))
    }

    @Test fun aPairedAddPhoneTicketRemembersThatThePhoneMayShowThisHq() {
        val shown = fold(BridgeEvent.Ticket("l", 60, show = true))
        assertTrue(shown.ticket!!.show)
        val done = fold(BridgeEvent.Decision("j", "paired"), BridgeEvent.TicketClosed(true, true), from = shown)
        assertEquals(TicketEnd.Paired, done.ticketEnd)
        assertEquals(TicketShow.Allowed, done.ticketShow)
    }

    @Test fun aRefusedPhoneKeepsItsReasonAndAnOrdinaryTicketHasNone() {
        val refused = fold(BridgeEvent.TicketClosed(true, false, "full"))
        assertEquals(TicketShow.Refused("full"), refused.ticketShow)
        assertEquals(TicketShow.Refused(BridgeReducer.SHOW_REFUSED), fold(BridgeEvent.TicketClosed(true, false)).ticketShow)
        assertNull(fold(BridgeEvent.TicketClosed(true)).ticketShow)
        // A code that expired unused says nothing about showing.
        assertNull(fold(BridgeEvent.TicketClosed(false, true)).ticketShow)
        // A new code starts clean.
        assertNull(fold(BridgeEvent.Ticket("l", 60), from = refused).ticketShow)
    }

    @Test fun theJoinerKnowsItIsOpeningTheOtherPhonesHq() {
        val s = fold(BridgeEvent.Digits("123456", true), BridgeEvent.Joined(hub, "Desk", true))
        assertEquals(JoinState.Done(hub, "Desk", true), s.join)
        assertEquals(JoinState.ShowDigits("123456", true), fold(BridgeEvent.Digits("123456", true)).join)
    }

    @Test fun theWordsSayWhatTheConfirmDoes() {
        assertTrue(PairingWords.wants("Note", "ab12cd34ef56", true).endsWith("This also lets it show your HQ: your chat and notes."))
        assertFalse(PairingWords.wants("Note", "ab12cd34ef56").contains("show your HQ"))
        assertEquals("Paired.", PairingWords.ended(TicketEnd.Paired))
        assertTrue(PairingWords.ended(TicketEnd.Paired, TicketShow.Allowed).contains("open this HQ"))
        assertTrue(PairingWords.ended(TicketEnd.Paired, TicketShow.Refused("full")).contains("full"))
        assertTrue(PairingWords.joined("Desk", hub, true).contains("Opening its HQ"))
        assertTrue(PairingWords.joined("Desk", hub, true, FollowState.Failed("did not answer")).contains("did not answer"))
        assertTrue(PairingWords.joined("Desk", hub).contains("Check that this is the device you meant."))
    }
}
