package example.hq.spike.bridge

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Each line is a line `hq bridge run` really printed (see crates/hq-cli/src/commands/bridge_control.rs). */
class BridgeWireTest {
    private fun parse(line: String) = BridgeWire.parse(line)

    @Test fun readyNamesTheDeviceAndTheRelay() {
        val e = parse("""{"event":"ready","id":"66902dde","name":"emu","relay":"default","version":1}""") as BridgeEvent.Ready
        assertEquals("66902dde", e.id)
        assertEquals("emu", e.name)
        assertEquals("default", e.relay)
    }

    @Test fun aTicketCarriesTheLinkAndItsLifetime() {
        val e = parse("""{"event":"ticket","expires_in_secs":60,"link":"hqpair://ticket/abc"}""") as BridgeEvent.Ticket
        assertEquals("hqpair://ticket/abc", e.link)
        assertEquals(60, e.expiresInSecs)
    }

    @Test fun aRequestNeverCarriesTheDigits() {
        val e = parse("""{"event":"request","joiner":"ab12","name":"Pixel","window_secs":120}""") as BridgeEvent.Request
        assertEquals(BridgeEvent.Request("ab12", "Pixel", 120), e)
    }

    @Test fun peersKeepTheirTimesAndRevocations() {
        val e = parse("""{"event":"peers","peers":[{"id":"aa","name":"Desk","paired_at":100,"last_seen_at":null,"revoked_at":null},{"id":"bb","name":"Old","paired_at":50,"last_seen_at":60,"revoked_at":70,"quantum_safe":false}]}""") as BridgeEvent.Peers
        assertEquals(2, e.peers.size)
        assertEquals(BridgePeer("aa", "Desk", 100, null, null), e.peers[0])
        assertTrue(e.peers[0].active)
        assertFalse(e.peers[1].active)
        assertEquals(60L, e.peers[1].lastSeenAt)
    }

    @Test fun aPingReportsAnErrorOrTimes() {
        val ok = parse("""{"event":"ping","id":"aa","connect_ms":900,"median_ms":6,"path":"direct","error":null}""") as BridgeEvent.Ping
        assertEquals(BridgeEvent.Ping("aa", 900, 6, "direct", null), ok)
        val bad = parse("""{"event":"ping","id":"aa","error":"that device is not paired"}""") as BridgeEvent.Ping
        assertEquals("that device is not paired", bad.error)
        assertNull(bad.medianMs)
    }

    @Test fun anUnknownEventOrABrokenLineIsSkippedNotFatal() {
        assertNull(parse("""{"event":"from_the_future"}"""))
        assertNull(parse("not json"))
        assertNull(parse(""))
    }

    @Test fun furtherEdgesAreToldAndAskedFor() {
        assertEquals(BridgeEvent.EdgeAdded("x.edge.example.net"), parse("""{"event":"edge_added","hostname":"x.edge.example.net"}"""))
        val status = parse("""{"event":"edge_status","registered":true,"domain":"edge.example.com","hostname":"x.edge.example.com","also":["x.edge.example.net"]}""") as BridgeEvent.EdgeStatus
        assertEquals(listOf("x.edge.example.net"), status.also)
        assertEquals(true, org.json.JSONObject(BridgeWire.edgeRegister("hqpair://ticket/abc", also = true)).getBoolean("also"))
    }

    @Test fun theServedWebsiteIsToldAndAskedFor() {
        assertEquals(BridgeEvent.Site(true, "www.example.com", 8080, true), parse("""{"event":"site","on":true,"domain":"www.example.com","port":8080,"restart":true}"""))
        val ask = org.json.JSONObject(BridgeWire.siteServe("www.example.com", 8080, agreeToCaTerms = true))
        assertEquals("site_serve", ask.getString("cmd"))
        assertEquals("www.example.com", ask.getString("domain"))
        assertEquals(8080, ask.getInt("port"))
        assertEquals(true, ask.getBoolean("agree_to_ca_terms"))
    }

    @Test fun errorsKeepTheCommandThatFailed() {
        assertEquals(BridgeEvent.Failed("digits", "no device is waiting for digits"), parse("""{"event":"error","cmd":"digits","message":"no device is waiting for digits"}"""))
    }

    @Test fun commandsAreOneLineOfJson() {
        val line = BridgeWire.open(60)
        assertFalse(line.contains('\n'))
        assertEquals("open", JSONObject(line).getString("cmd"))
        assertEquals(60, JSONObject(line).getInt("ttl_secs"))
        assertEquals("123456", JSONObject(BridgeWire.digits("123456")).getString("value"))
        assertEquals("network_change", JSONObject(BridgeWire.networkChange()).getString("cmd"))
        assertEquals("quit", JSONObject(BridgeWire.quit()).getString("cmd"))
    }

    @Test fun aLinkWithQuotesStaysOneLine() {
        val line = BridgeWire.join("hqpair://ticket/a\"b\\c")
        assertFalse(line.contains('\n'))
        assertEquals("hqpair://ticket/a\"b\\c", JSONObject(line).getString("link"))
    }

    @Test fun theRelayFileCanOnlyHoldWhatHqTakesAndNothingMeansTheDefaultRelay() {
        assertEquals("none", BridgeSupervisor.relayOrDefault("none"))
        assertEquals("default", BridgeSupervisor.relayOrDefault(null))
        assertEquals("https://relay.example.com", BridgeSupervisor.relayOrDefault("https://relay.example.com"))
        assertEquals("default", BridgeSupervisor.relayOrDefault("--no-addrs"))
        assertEquals("default", BridgeSupervisor.relayOrDefault("https://relay.example.com --bind 0.0.0.0:1"))
        assertEquals("default", BridgeSupervisor.relayOrDefault("default"))
        assertEquals("none", BridgeSupervisor.relayOrDefault("none"))
        assertEquals("default", BridgeSupervisor.relayOrDefault("https://"))
        assertFalse(BridgeSupervisor.validRelay("http://relay.example.com"))
    }

    @Test fun anEdgeRegistrationIsToldInItsOwnEvents() {
        assertEquals(BridgeEvent.EdgeDigits("123456"), parse("""{"event":"edge_digits","value":"123456"}"""))
        val e = parse("""{"event":"edge_registered","registered":true,"id":"ab","domain":"edge.example.com","hostname":"x.edge.example.com","relay":"https://relay.edge.example.com"}""")
        assertEquals(BridgeEvent.EdgeRegistered("ab", "edge.example.com", "x.edge.example.com", "https://relay.edge.example.com"), e)
        assertEquals(BridgeEvent.EdgeStatus(false, "", "", null), parse("""{"event":"edge_status","registered":false}"""))
        assertEquals(BridgeEvent.EdgeFailed("no"), parse("""{"event":"edge_failed","why":"no"}"""))
    }

    @Test fun edgeCommandsAreOneLineEach() {
        val c = JSONObject(BridgeWire.edgeRegister("hqpair://ticket/a", replace = true))
        assertEquals("edge_register", c.getString("cmd"))
        assertTrue(c.getBoolean("replace"))
        assertFalse(JSONObject(BridgeWire.edgeRegister("hqpair://ticket/a")).has("replace"))
        assertEquals("edge_forget", JSONObject(BridgeWire.edgeForget()).getString("cmd"))
    }

    @Test fun theConnectorCommandsAndEventsRoundTrip() {
        val c = JSONObject(BridgeWire.connectorEnable(true))
        assertEquals("connector_enable", c.getString("cmd"))
        assertTrue(c.getBoolean("agree_to_ca_terms"))
        assertEquals(BridgeEvent.ConnectorEnabled("https://x.edge.example.com", "http://127.0.0.1:5678"), parse("""{"event":"connector_enabled","public_url":"https://x.edge.example.com","consent_url":"http://127.0.0.1:5678"}"""))
        assertEquals(BridgeEvent.ConnectorDisabled, parse("""{"event":"connector_disabled"}"""))
    }

    @Test fun theConnectorStatusCarriesTheWindowAndTheGrants() {
        val e = parse("""{"event":"connector_status","enabled":true,"public_url":"https://x.edge.example.com","armed_until":1797564468,"grants":[{"id":"g1","label":"Claude","client":"Claude","scope":"full","last_used_at":null,"expires_at":9}]}""")
        assertEquals(BridgeEvent.ConnectorStatus(true, "https://x.edge.example.com", 1797564468L, listOf(ConnectorGrant("g1", "Claude", "Claude", "full", null))), e)
        assertEquals(BridgeEvent.ConnectorStatus(false, null, null, emptyList()), parse("""{"event":"connector_status","enabled":false,"public_url":null,"armed_until":null,"grants":[]}"""))
        assertEquals(BridgeEvent.ConnectorArmed(5), parse("""{"event":"connector_armed","until":5}"""))
        assertEquals("connector_arm", JSONObject(BridgeWire.connectorArm()).getString("cmd"))
        assertEquals("g1", JSONObject(BridgeWire.connectorRevoke("g1")).getString("id"))
    }
}
