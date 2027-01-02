package example.hq.spike.bridge

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class BridgeReducerTest {
    private val now = 1_000_000L
    private fun fold(vararg events: BridgeEvent, from: BridgeState = BridgeState(enabled = true)) =
        events.fold(from) { s, e -> BridgeReducer.reduce(s, e, now) }

    @Test fun readyMarksTheBridgeRunning() {
        val s = fold(BridgeEvent.Ready("aa", "emu", "default"))
        assertTrue(s.running)
        assertEquals("aa", s.deviceId)
    }

    @Test fun aTicketCountsDownFromItsLifetime() {
        val s = fold(BridgeEvent.Ticket("hqpair://ticket/x", 60))
        assertEquals(now + 60_000, s.ticket?.endsAt)
    }

    @Test fun aRequestThenAPairedDecisionClosesTheWaitAndRemembersHowItEnded() {
        val s = fold(
            BridgeEvent.Ticket("l", 60), BridgeEvent.Request("j", "Pixel", 120),
            BridgeEvent.Decision("j", "paired"), BridgeEvent.TicketClosed(true),
        )
        assertNull(s.request)
        assertNull(s.ticket)
        assertEquals(TicketEnd.Paired, s.ticketEnd)
    }

    @Test fun wrongDigitsAndLateAnswersAreTold() {
        assertEquals(TicketEnd.Declined, fold(BridgeEvent.Decision("j", "declined")).ticketEnd)
        assertEquals(TicketEnd.TooLate, fold(BridgeEvent.Decision("j", "too_late")).ticketEnd)
    }

    @Test fun aTicketThatRunsOutIsExpiredNotPaired() {
        assertEquals(TicketEnd.Expired, fold(BridgeEvent.Ticket("l", 60), BridgeEvent.TicketClosed(false)).ticketEnd)
    }

    @Test fun aNewTicketForgetsHowTheLastOneEnded() {
        val s = fold(BridgeEvent.TicketClosed(false), BridgeEvent.Ticket("l", 60))
        assertNull(s.ticketEnd)
        assertNotNull(s.ticket)
    }

    @Test fun joiningShowsTheDigitsThenTheResult() {
        val shown = fold(BridgeEvent.Digits("123456"))
        assertEquals(JoinState.ShowDigits("123456"), shown.join)
        assertEquals(JoinState.Done("aa", "Desk"), fold(BridgeEvent.Joined("aa", "Desk"), from = shown).join)
        assertEquals(JoinState.Failed("no"), fold(BridgeEvent.JoinFailed("no"), from = shown).join)
    }

    @Test fun revokingTakesThePeerOffTheListAtOnce() {
        val peers = listOf(BridgePeer("aa", "A", 1, null, null), BridgePeer("bb", "B", 2, null, null))
        val s = fold(BridgeEvent.Peers(peers), BridgeEvent.Revoked("aa", true))
        assertEquals(listOf("bb"), s.peers?.map { it.id })
    }

    @Test fun whenTheChildEndsNothingItShowedIsStillTrue() {
        val s = BridgeReducer.stopped(fold(BridgeEvent.Ready("aa", "n", "r"), BridgeEvent.Ticket("l", 60), BridgeEvent.Request("j", "P", 1)))
        assertEquals(false, s.running)
        assertNull(s.ticket)
        assertNull(s.request)
    }

    @Test fun aFailedOpenEndsTheWaitForACodeAndAFailedJoinEndsTheJoin() {
        val open = fold(BridgeEvent.Failed("open", "could not bind"))
        assertEquals(TicketEnd.Failed, open.ticketEnd)
        assertNull(open.ticket)
        assertEquals(true, open.lineIsError)
        assertEquals(JoinState.Failed("no route"), fold(BridgeEvent.Failed("join", "no route")).join)
        val digitsFailed = fold(BridgeEvent.Failed("digits", "busy"))
        assertEquals("busy", digitsFailed.line)
        assertEquals(true, digitsFailed.lineIsError)
        assertEquals(false, fold(BridgeEvent.Revoked("aa", true)).lineIsError)
        val afterReady = BridgeReducer.reduce(digitsFailed, BridgeEvent.Ready("aa", "n", "r"), now)
        assertNull(afterReady.line)
        assertEquals(false, afterReady.lineIsError)
        val afterTicket = BridgeReducer.reduce(digitsFailed, BridgeEvent.Ticket("l", 60), now)
        assertNull(afterTicket.line)
        assertEquals(false, afterTicket.lineIsError)
        val afterJoined = BridgeReducer.reduce(digitsFailed, BridgeEvent.Joined("aa", "A"), now)
        assertNull(afterJoined.line)
        assertEquals(false, afterJoined.lineIsError)
    }

    @Test fun aChildThatEndsTakesItsListAndAJoinInFlightWithIt() {
        val s = BridgeReducer.stopped(fold(BridgeEvent.Peers(listOf(BridgePeer("aa", "A", 1, null, null))), BridgeEvent.Digits("123456")))
        assertNull(s.peers)
        assertEquals(JoinState.Failed(BridgeReducer.BRIDGE_STOPPED), s.join)
        assertEquals(JoinState.Done("aa", "A"), BridgeReducer.stopped(fold(BridgeEvent.Joined("aa", "A"))).join)
    }

    @Test fun theEndOfATicketHasTheLastWordOnWhetherADevicePaired() {
        // "Too late" was said, and then the device turned out to be on the list.
        val s = fold(BridgeEvent.Decision("j", "too_late"), BridgeEvent.TicketClosed(true))
        assertEquals(TicketEnd.Paired, s.ticketEnd)
        assertEquals(TicketEnd.TooLate, fold(BridgeEvent.Decision("j", "too_late"), BridgeEvent.TicketClosed(false)).ticketEnd)
    }

    @Test fun anEdgeRegistrationShowsDigitsThenRecordsTheName() {
        val digits = fold(BridgeEvent.EdgeDigits("111222"))
        assertEquals(EdgeState.ShowDigits("111222"), digits.edge)
        val done = fold(BridgeEvent.EdgeRegistered("ab", "edge.example.com", "x.edge.example.com", null), from = digits)
        assertEquals(EdgeState.Idle, done.edge)
        assertEquals("x.edge.example.com", done.edgeInfo?.hostname)
        assertNull(fold(BridgeEvent.EdgeForgotten(true), from = done).edgeInfo)
    }

    @Test fun aRefusedRegistrationFailsAndAStoppedBridgeEndsOneInFlight() {
        assertEquals(EdgeState.Failed("no"), fold(BridgeEvent.EdgeFailed("no")).edge)
        assertEquals(EdgeState.Failed("x"), fold(BridgeEvent.Failed("edge_register", "x")).edge)
        val stopped = BridgeReducer.stopped(fold(BridgeEvent.EdgeDigits("1")))
        assertTrue(stopped.edge is EdgeState.Failed)
    }

    @Test fun theConnectorIsKnownOnlyWhileItIsOn() {
        val on = fold(BridgeEvent.ConnectorEnabled("https://x.edge.example.com", "http://127.0.0.1:5678"))
        assertEquals("https://x.edge.example.com", on.connector?.publicUrl)
        assertNull(fold(BridgeEvent.ConnectorDisabled, from = on).connector)
    }

    @Test fun aHeldConnectionIsTurnedBackOnOnlyWhenTheBridgeSaysItWas() {
        val held = ConnectorGrant("g1", "Claude", "Claude", "full", null, held = true)
        val on = fold(BridgeEvent.ConnectorStatus(true, "https://x.edge.example.com", null, listOf(held)))
        assertEquals(listOf(held), fold(BridgeEvent.ConnectorResumed("g1", false), from = on).connector?.grants)
        assertEquals(listOf(held.copy(held = false)), fold(BridgeEvent.ConnectorResumed("g1", true), from = on).connector?.grants)
    }

    @Test fun theWindowAndTheGrantsFollowTheBridgesWords() {
        val grant = ConnectorGrant("g1", "Claude", "Claude", "full", null)
        val on = fold(BridgeEvent.ConnectorStatus(true, "https://x.edge.example.com", null, listOf(grant)))
        assertEquals(listOf(grant), on.connector?.grants)
        assertTrue(on.connector?.armed(now) == false)
        val armed = fold(BridgeEvent.ConnectorArmed(2_000), from = on)
        assertEquals(2_000_000L, armed.connector?.armedUntilMs)
        assertTrue(armed.connector?.armed(1_999_000L) == true)
        assertTrue(armed.connector?.armed(2_000_001L) == false)
        assertNull(fold(BridgeEvent.ConnectorDisarmed, from = armed).connector?.armedUntilMs)
        assertTrue(fold(BridgeEvent.ConnectorRevoked("g1", true), from = on).connector?.grants?.isEmpty() == true)
        assertTrue(fold(BridgeEvent.ConnectorOff(1), from = armed).connector?.grants?.isEmpty() == true)
    }

    @Test fun aConnectorConfiguredOffIsShownAsNotSetUp() {
        val off = fold(BridgeEvent.ConnectorStatus(false, null, null, emptyList()))
        assertNull(off.connector)
    }
}
