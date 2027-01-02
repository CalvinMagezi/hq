package example.hq.spike.bridge

import org.json.JSONArray
import org.json.JSONObject

/** One paired device, as `hq bridge run` reports it. [name] is text the other device chose: show it, never trust it. */
/** Times are seconds since 1970, as the database keeps them. */
data class BridgePeer(
    val id: String,
    val name: String,
    val pairedAt: Long,
    val lastSeenAt: Long?,
    val revokedAt: Long?,
    /** Whether the newest connection agreed quantum-safe keys; null before there was one. */
    val quantumSafe: Boolean? = null,
    /** Whether this phone lets it keep a live copy of its HQ (`bridge.standbys`). */
    val keepsCopy: Boolean = false,
) {
    val active: Boolean get() = revokedAt == null
}

/** One client Claude connected as. Times are seconds since 1970. [label] and [client] are text the other side chose: show them, never trust them. */
/** [held]: on hold since HQ was moved or restored, until the owner turns it back on. */
data class ConnectorGrant(val id: String, val label: String, val client: String, val scope: String, val lastUsedAt: Long?, val held: Boolean = false)

/** What `hq bridge run` says on its standard output, one JSON object per line. */
sealed interface BridgeEvent {
    data class Ready(val id: String, val name: String, val relay: String) : BridgeEvent
    /** The pairing link of the open ticket. It holds the one-time code: show it, never log it. */
    data class Ticket(val link: String, val expiresInSecs: Int, val show: Boolean = false) : BridgeEvent
    /** Someone scanned the ticket and waits for the six digits their screen shows. */
    data class Request(val joiner: String, val name: String, val windowSecs: Int) : BridgeEvent
    data class Decision(val joiner: String, val result: String) : BridgeEvent
    /** [show] is set only when the ticket was made for adding a phone and something paired: whether that phone was let show this HQ, and why not. */
    data class TicketClosed(val paired: Boolean, val show: Boolean? = null, val showWhy: String? = null) : BridgeEvent
    /** The six digits to show while this phone joins; the person types them on the other device. */
    data class Digits(val value: String, val show: Boolean = false) : BridgeEvent
    /** [show]: the other phone offered to let this one show its HQ, so this phone opens it. */
    data class Joined(val id: String, val name: String, val show: Boolean = false) : BridgeEvent
    data class JoinFailed(val why: String) : BridgeEvent
    data class Peers(val peers: List<BridgePeer>) : BridgeEvent
    data class Revoked(val id: String, val changed: Boolean) : BridgeEvent
    data class Ping(val id: String, val connectMs: Long?, val medianMs: Long?, val path: String?, val error: String?) : BridgeEvent
    data class Keep(val id: String, val up: Boolean, val rttMs: Long?, val path: String?, val downMs: Long?) : BridgeEvent
    data class Failed(val cmd: String, val message: String) : BridgeEvent
    /** Six digits to read out to the person giving model access; they type them on their machine. */
    data class ProvisionDigits(val value: String) : BridgeEvent
    /** The giver accepted the digits and sent a key; `hq` is testing it with the provider. */
    data class ProvisionChecking(val from: String) : BridgeEvent
    /**
     * The key passed the test. The only event that holds a secret: it is sealed at once by [BridgeSupervisor] and never
     * kept in screen state. [credential] is the name hq reads it from; [model] is the giver's choice, if any.
     */
    class ProvisionGiven(val from: String, val provider: String, val credential: String, val key: String, val model: String?) : BridgeEvent {
        override fun toString() = "ProvisionGiven(from=$from, provider=$provider, credential=$credential, key=[redacted], model=$model)"
    }
    /** The giver's model, or the provider's low-cost one, is now the default. */
    data class ProvisionDone(val model: String) : BridgeEvent
    /** No key: [reason] is one of keyed, bad_link, unreachable, refused, declined, bad_key; [why] is detail. */
    data class ProvisionFailed(val reason: String, val why: String) : BridgeEvent
    /** The code to enter on GitHub, and the page to enter it on. */
    data class CopilotCode(val userCode: String, val verificationUri: String, val expiresInSecs: Int) : BridgeEvent
    /** The code was entered; hq is checking that the account has a Copilot seat. */
    data object CopilotChecking : BridgeEvent
    /**
     * The seat works. The only copilot event that holds a secret: [BridgeSupervisor] seals [token] under [credential] at once
     * and it is never kept in screen state. [line] says whose seat it is; [model] is the one hq chose; [host] is the company
     * address, or null for github.com.
     */
    class CopilotGiven(val credential: String, val token: String, val host: String?, val model: String, val line: String, val plan: String) : BridgeEvent {
        override fun toString() = "CopilotGiven(credential=$credential, token=[redacted], host=$host, model=$model, plan=$plan)"
    }
    /** The model and address are written: HQ answers with [model]. */
    data class CopilotDone(val model: String, val changedModel: Boolean) : BridgeEvent
    /** No seat: [reason] is a stable word (bad_host, no_seat, org_blocked, sso_required, ...); [message] and [next] are hq's plain sentences. */
    data class CopilotFailed(val reason: String, val message: String, val next: String) : BridgeEvent
    /** The six digits to type on the edge machine while this phone registers with it. */
    data class EdgeDigits(val value: String) : BridgeEvent
    /** The edge accepted this phone. [hostname] is the public name it is reached at; [relay] is the edge's own relay, if it hosts one. */
    data class EdgeRegistered(val id: String, val domain: String, val hostname: String, val relay: String?) : BridgeEvent
    /** [registered] false means no edge is recorded; the other fields are then empty. */
    data class EdgeStatus(val registered: Boolean, val domain: String, val hostname: String, val relay: String?, val also: List<String> = emptyList()) : BridgeEvent
    /** A further edge accepted this phone; the bridge uses its relay once it starts again. */
    data class EdgeAdded(val hostname: String) : BridgeEvent
    data class EdgeFailed(val why: String) : BridgeEvent
    data class EdgeForgotten(val changed: Boolean) : BridgeEvent
    /** The website this phone serves behind its edge. [restart]: it changed, and the bridge reads it only when it starts. */
    data class Site(val on: Boolean, val domain: String, val port: Int, val restart: Boolean) : BridgeEvent
    /** The connector settings are written; HQ reads them when it starts, so the app restarts it. */
    data class ConnectorEnabled(val publicUrl: String, val consentUrl: String) : BridgeEvent
    data object ConnectorDisabled : BridgeEvent
    /** [armedUntil] is seconds since 1970, or null while no connection is being accepted. */
    data class ConnectorStatus(val enabled: Boolean, val publicUrl: String?, val armedUntil: Long?, val grants: List<ConnectorGrant>) : BridgeEvent
    data class ConnectorArmed(val until: Long) : BridgeEvent
    data object ConnectorDisarmed : BridgeEvent
    data class ConnectorRevoked(val id: String, val changed: Boolean) : BridgeEvent
    data class ConnectorResumed(val id: String, val changed: Boolean) : BridgeEvent
    data class ConnectorOff(val revoked: Int) : BridgeEvent
    /** A paired phone was added to or removed from the phones that may show this HQ. HQ reads the list when it starts, so [restart] asks the app to start it again. */
    data class FollowAllowed(val id: String, val allow: Boolean, val restart: Boolean) : BridgeEvent

    /** A paired device was let ask how this phone is (`bridge.facts_peers`), or stopped. The bridge offers it again when it starts. */
    data class StandbyAllowed(val id: String, val allow: Boolean, val restart: Boolean) : BridgeEvent
    data class FactsAllowed(val id: String, val allow: Boolean, val restart: Boolean) : BridgeEvent
    data class AppsAllowed(val id: String, val allow: Boolean, val restart: Boolean) : BridgeEvent
    /** A paired device was let switch this phone's hotspot (`bridge.hotspot_peers`), or stopped. The bridge offers it again when it starts. */
    data class HotspotAllowed(val id: String, val allow: Boolean, val restart: Boolean) : BridgeEvent
    /**
     * The hub gave its sign-in and a loopback [port] now reaches its web app. The only follow event that holds a secret: [BridgeSupervisor]
     * keeps [token] in memory in [FollowSession] and it is never kept in screen state or logged.
     */
    class FollowGiven(val port: Int, val token: String) : BridgeEvent {
        override fun toString() = "FollowGiven(port=$port, token=[redacted])"
    }
    data class FollowStopped(val wasOpen: Boolean) : BridgeEvent
    /** How the shown HQ is reached now: [path] is `direct`, `relay` or `none`, [rttMs] one round trip, [heardSecs] since it was last reached. */
    data class FollowLink(val path: String, val rttMs: Long?, val heardSecs: Long?) : BridgeEvent
    /** The shown hub looks to need a move. [go] is `hand_over`, `take_over` or `none` (withdrawn); [text] is the plain words. */
    data class HubAdvice(val go: String, val why: String, val text: String) : BridgeEvent
    /** The phone [peer], let show this HQ, has since become the HQ itself at [term]: this phone steps aside. */
    data class HubMoved(val peer: String, val term: Long) : BridgeEvent
    /** A paired follower asks this phone to let go of HQ: turn it down, take a last backup, answer with `handover_ready`. */
    data object HandoverAsked : BridgeEvent
    /** The phone HQ was asked of answered: [ok] when it let go, otherwise [reason] in plain words. */
    data class HandoverResult(val ok: Boolean, val reason: String) : BridgeEvent
    /** The newest backup of the shown HQ is held on this phone. [modified] is when the hub wrote it, in seconds; [new] is false when it was already held. */
    data class WarmCopy(val name: String, val size: Long, val modified: Long, val new: Boolean, val held: String? = null) : BridgeEvent
    data object Bye : BridgeEvent
}

/** The two lines of the control protocol (`docs/HQ_MOBILE.md`, "The bridge"). Pure, so each line is tested from a real example. */
object BridgeWire {
    const val DEFAULT_TICKET_SECS = 600

    /** Null for a line that is not a known event, so a newer `hq` can add events without breaking an older app. */
    fun parse(line: String): BridgeEvent? {
        val o = try { JSONObject(line) } catch (e: org.json.JSONException) { return null }
        return when (o.optString("event")) {
            "ready" -> BridgeEvent.Ready(o.optString("id"), o.optString("name"), o.optString("relay"))
            "ticket" -> BridgeEvent.Ticket(o.optString("link"), o.optInt("expires_in_secs"), o.optBoolean("show"))
            "request" -> BridgeEvent.Request(o.optString("joiner"), o.optString("name"), o.optInt("window_secs"))
            "decision" -> BridgeEvent.Decision(o.optString("joiner"), o.optString("result"))
            "ticket_closed" -> BridgeEvent.TicketClosed(o.optBoolean("paired"), if (o.has("show")) o.optBoolean("show") else null, o.stringOrNull("show_why"))
            "digits" -> BridgeEvent.Digits(o.optString("value"), o.optBoolean("show"))
            "joined" -> BridgeEvent.Joined(o.optString("id"), o.optString("name"), o.optBoolean("show"))
            "join_failed" -> BridgeEvent.JoinFailed(o.optString("why"))
            "peers" -> BridgeEvent.Peers(peers(o.optJSONArray("peers")))
            "revoked" -> BridgeEvent.Revoked(o.optString("id"), o.optBoolean("changed"))
            "ping" -> BridgeEvent.Ping(o.optString("id"), o.longOrNull("connect_ms"), o.longOrNull("median_ms"), o.stringOrNull("path"), o.stringOrNull("error"))
            "keep" -> BridgeEvent.Keep(o.optString("id"), o.optString("state") == "up", o.longOrNull("rtt_ms"), o.stringOrNull("path"), o.longOrNull("down_ms"))
            "error" -> BridgeEvent.Failed(o.optString("cmd"), o.optString("message"))
            "provision_digits" -> BridgeEvent.ProvisionDigits(o.optString("value"))
            "provision_checking" -> BridgeEvent.ProvisionChecking(o.optString("from"))
            "provision_given" -> BridgeEvent.ProvisionGiven(o.optString("from"), o.optString("provider"), o.optString("credential"), o.optString("key"), o.stringOrNull("model"))
            "provision_done" -> BridgeEvent.ProvisionDone(o.optString("model"))
            "provision_failed" -> BridgeEvent.ProvisionFailed(o.optString("reason"), o.optString("why"))
            "copilot_code" -> BridgeEvent.CopilotCode(o.optString("user_code"), o.optString("verification_uri"), o.optInt("expires_in"))
            "copilot_checking" -> BridgeEvent.CopilotChecking
            "copilot_given" -> BridgeEvent.CopilotGiven(o.optString("credential"), o.optString("token"), o.stringOrNull("host"), o.optString("model"), o.optString("line"), o.optString("plan"))
            "copilot_done" -> BridgeEvent.CopilotDone(o.optString("model"), o.optBoolean("changed_model"))
            "copilot_failed" -> BridgeEvent.CopilotFailed(o.optString("reason"), o.optString("message"), o.optString("next"))
            "edge_digits" -> BridgeEvent.EdgeDigits(o.optString("value"))
            "edge_registered" -> BridgeEvent.EdgeRegistered(o.optString("id"), o.optString("domain"), o.optString("hostname"), o.stringOrNull("relay"))
            "edge_status" -> BridgeEvent.EdgeStatus(o.optBoolean("registered"), o.optString("domain"), o.optString("hostname"), o.stringOrNull("relay"), strings(o.optJSONArray("also")))
            "edge_added" -> BridgeEvent.EdgeAdded(o.optString("hostname"))
            "edge_failed" -> BridgeEvent.EdgeFailed(o.optString("why"))
            "connector_enabled" -> BridgeEvent.ConnectorEnabled(o.optString("public_url"), o.optString("consent_url"))
            "connector_disabled" -> BridgeEvent.ConnectorDisabled
            "connector_status" -> BridgeEvent.ConnectorStatus(o.optBoolean("enabled"), o.stringOrNull("public_url"), o.longOrNull("armed_until"), grants(o.optJSONArray("grants")))
            "connector_armed" -> BridgeEvent.ConnectorArmed(o.optLong("until"))
            "connector_disarmed" -> BridgeEvent.ConnectorDisarmed
            "connector_revoked" -> BridgeEvent.ConnectorRevoked(o.optString("id"), o.optBoolean("changed"))
            "connector_resumed" -> BridgeEvent.ConnectorResumed(o.optString("id"), o.optBoolean("changed"))
            "connector_off" -> BridgeEvent.ConnectorOff(o.optInt("revoked"))
            "edge_forgotten" -> BridgeEvent.EdgeForgotten(o.optBoolean("changed"))
            "site" -> BridgeEvent.Site(o.optBoolean("on"), o.optString("domain"), o.optInt("port"), o.optBoolean("restart"))
            "follow_allowed" -> BridgeEvent.FollowAllowed(o.optString("id"), o.optBoolean("allow"), o.optBoolean("restart"))
            "standby_allowed" -> BridgeEvent.StandbyAllowed(o.optString("id"), o.optBoolean("allow"), o.optBoolean("restart"))
            "facts_allowed" -> BridgeEvent.FactsAllowed(o.optString("id"), o.optBoolean("allow"), o.optBoolean("restart"))
            "apps_allowed" -> BridgeEvent.AppsAllowed(o.optString("id"), o.optBoolean("allow"), o.optBoolean("restart"))
            "hotspot_allowed" -> BridgeEvent.HotspotAllowed(o.optString("id"), o.optBoolean("allow"), o.optBoolean("restart"))
            "follow_given" -> BridgeEvent.FollowGiven(o.optInt("port"), o.optString("token"))
            "follow_stopped" -> BridgeEvent.FollowStopped(o.optBoolean("was_open"))
            "follow_link" -> BridgeEvent.FollowLink(o.optString("path", "none"), o.longOrNull("rtt_ms"), o.longOrNull("heard_secs"))
            "hub_advice" -> BridgeEvent.HubAdvice(o.optString("move", "none"), o.optString("why"), o.optString("text"))
            "hub_moved" -> BridgeEvent.HubMoved(o.optString("peer"), o.optLong("term"))
            "handover_asked" -> BridgeEvent.HandoverAsked
            "handover_result" -> BridgeEvent.HandoverResult(o.optBoolean("ok"), o.optString("reason"))
            "warm_copy" -> BridgeEvent.WarmCopy(o.optString("name"), o.optLong("size"), o.optLong("modified"), o.optBoolean("new"), o.optString("held").takeIf { it.isNotEmpty() })
            "bye" -> BridgeEvent.Bye
            else -> null
        }
    }

    private fun peers(a: JSONArray?): List<BridgePeer> = (0 until (a?.length() ?: 0)).mapNotNull { i ->
        val p = a?.optJSONObject(i) ?: return@mapNotNull null
        BridgePeer(p.optString("id"), p.optString("name"), p.optLong("paired_at"), p.longOrNull("last_seen_at"), p.longOrNull("revoked_at"), p.opt("quantum_safe") as? Boolean, p.optBoolean("keeps_copy"))
    }

    private fun strings(a: JSONArray?): List<String> = (0 until (a?.length() ?: 0)).mapNotNull { a?.optString(it)?.takeIf(String::isNotBlank) }

    private fun grants(a: JSONArray?): List<ConnectorGrant> = (0 until (a?.length() ?: 0)).mapNotNull { i ->
        val g = a?.optJSONObject(i) ?: return@mapNotNull null
        ConnectorGrant(g.optString("id"), g.optString("label"), g.optString("client"), g.optString("scope"), g.longOrNull("last_used_at"), g.optBoolean("held"))
    }

    private fun JSONObject.stringOrNull(name: String): String? = if (has(name) && !isNull(name)) optString(name) else null
    private fun JSONObject.longOrNull(name: String): Long? = if (has(name) && !isNull(name)) optLong(name) else null

    /** [show]: add a phone. The one that pairs on this code is also let show this HQ, on the same confirm. */
    fun open(ttlSecs: Int = DEFAULT_TICKET_SECS, show: Boolean = false) = line("open") { put("ttl_secs", ttlSecs); if (show) put("show", true) }
    fun cancel() = line("cancel")
    fun digits(value: String) = line("digits") { put("value", value) }
    fun join(link: String) = line("join") { put("link", link) }
    fun peers() = line("peers")
    fun revoke(id: String) = line("revoke") { put("id", id) }
    fun networkChange() = line("network_change")
    fun ping(id: String, count: Int = 3) = line("ping") { put("id", id); put("count", count) }
    fun keep(id: String) = line("keep") { put("id", id) }
    fun keepStop() = line("keep_stop")
    fun provisionReceive(link: String) = line("provision_receive") { put("link", link) }
    fun provisionSaved() = line("provision_saved")
    /** [host] is `name.ghe.com` for an organization on GitHub Enterprise Cloud, or null for github.com. */
    fun copilotSignin(host: String? = null) = line("copilot_signin") { if (!host.isNullOrBlank()) put("host", host.trim()) }
    fun copilotSaved() = line("copilot_saved")
    fun copilotCancel() = line("copilot_cancel")
    fun edgeRegister(link: String, replace: Boolean = false, also: Boolean = false) = line("edge_register") { put("link", link); if (replace) put("replace", true); if (also) put("also", true) }
    fun edgeStatus() = line("edge_status")
    fun edgeForget() = line("edge_forget")
    /** Serves [domain] from [port] on this phone; [agreeToCaTerms] is the owner's yes to the certificate authority's agreement. */
    fun siteServe(domain: String, port: Int, agreeToCaTerms: Boolean) = line("site_serve") { put("domain", domain); put("port", port); put("agree_to_ca_terms", agreeToCaTerms) }
    fun siteStop() = line("site_stop")
    fun siteStatus() = line("site_status")
    /** [agreeToCaTerms] is the owner's yes to the certificate authority's subscriber agreement. */
    fun connectorEnable(agreeToCaTerms: Boolean) = line("connector_enable") { put("agree_to_ca_terms", agreeToCaTerms) }
    fun connectorDisable() = line("connector_disable")
    fun connectorStatus() = line("connector_status")
    fun connectorArm(minutes: Int? = null) = line("connector_arm") { if (minutes != null) put("minutes", minutes) }
    fun connectorDisarm() = line("connector_disarm")
    fun connectorRevoke(id: String) = line("connector_revoke") { put("id", id) }
    fun connectorResume(id: String) = line("connector_resume") { put("id", id) }
    fun connectorOff() = line("connector_off")
    /** On the phone that holds HQ: let the paired phone [id] show it, or stop letting it. */
    fun followAllow(id: String, allow: Boolean) = line("follow_allow") { put("id", id); put("allow", allow) }

    /** Lets a paired device ask how this phone is (battery, storage, memory, heat, network), or stops it. */
    fun standbyAllow(id: String, allow: Boolean) = line("standby_allow") { put("id", id); put("allow", allow) }
    fun factsAllow(id: String, allow: Boolean) = line("facts_allow") { put("id", id); put("allow", allow) }
    fun appsAllow(id: String, allow: Boolean) = line("apps_allow") { put("id", id); put("allow", allow) }
    fun hotspotAllow(id: String, allow: Boolean) = line("hotspot_allow") { put("id", id); put("allow", allow) }
    /** On the phone that shows another's HQ: ask the paired hub [id] for its sign-in and a port to its web app. */
    fun followRequest(id: String, waitSecs: Int = 0) = line("follow_request") { put("id", id); if (waitSecs > 0) put("wait_secs", waitSecs) }
    fun followStop() = line("follow_stop")
    /** [fresh] first asks the other phone to make a newer copy, when it can spare one. */
    fun warmPull(fresh: Boolean = false) = line("warm_pull") { if (fresh) put("fresh", true) }
    fun handoverRequest(id: String) = line("handover_request") { put("id", id) }
    /** This phone stopped running HQ because [peer] holds it at [term]. */
    fun hubYield(peer: String, term: Long) = line("hub_yield") { put("peer", peer); put("term", term) }
    fun handoverReady(ok: Boolean, reason: String = "") = line("handover_ready") { put("ok", ok); put("reason", reason) }
    fun quit() = line("quit")

    private fun line(cmd: String, extra: JSONObject.() -> Unit = {}): String = JSONObject().put("cmd", cmd).apply(extra).toString()
}
