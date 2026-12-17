package example.hq.spike.ui.secrets

import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.PendingSecret
import example.hq.spike.data.SECRET_CANCELLED
import example.hq.spike.data.SECRET_DELIVERED
import example.hq.spike.data.SecretResolution
import example.hq.spike.data.SecretVar
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SecretCardModelTest {
    private val request = PendingSecret("sr-1", "t-1", "studio", "repo_env", "/work/app", ".env.local", listOf(SecretVar("API_KEY", null, false), SecretVar("HOOK", null, true)), "Deploy", "")
    private val delivered = SecretResolution(SECRET_DELIVERED, "sr-1", listOf("API_KEY"), "studio:app/.env.local")

    @Test fun nothingIsRevealedAndNothingSubmitsUntilARequiredValueIsTyped() {
        val m = SecretCardModel(request)
        assertTrue(m.revealed.isEmpty())
        assertFalse(m.canSubmit)
        m.type("HOOK", "only-optional")
        assertFalse(m.canSubmit)
        m.type("API_KEY", "   ")
        assertFalse(m.canSubmit)
        m.type("API_KEY", "sk-test")
        assertTrue(m.canSubmit)
    }

    @Test fun theWindowNeedsToBeSecureOnlyWhileALineIsFocusedOrHoldsAValue() {
        val m = SecretCardModel(request)
        assertFalse(m.needsSecureWindow)
        m.focus("API_KEY", true)
        assertTrue(m.needsSecureWindow)
        m.focus("API_KEY", false)
        assertFalse(m.needsSecureWindow)
        m.type("HOOK", "hook")
        assertTrue(m.needsSecureWindow)
        m.type("HOOK", "")
        assertFalse(m.needsSecureWindow)
    }

    @Test fun theEyeTogglesOneVariable() {
        val m = SecretCardModel(request)
        m.toggle("API_KEY")
        assertEquals(setOf("API_KEY"), m.revealed)
        m.toggle("API_KEY")
        assertTrue(m.revealed.isEmpty())
    }

    @Test fun submitSendsOnlyNonEmptyValuesInRequestOrderAndClearsEverything() = runBlocking {
        val m = SecretCardModel(request)
        m.type("API_KEY", "sk-test")
        m.type("HOOK", "")
        m.toggle("API_KEY")
        var sent: Pair<String, Map<String, String>>? = null
        val res = m.submit { id, values -> sent = id to values; delivered }
        assertEquals("sr-1" to mapOf("API_KEY" to "sk-test"), sent)
        assertEquals(delivered, res)
        assertTrue(m.values.isEmpty())
        assertTrue(m.revealed.isEmpty())
        assertFalse(m.busy)
    }

    @Test fun aFailureTheOwnerCanRetryKeepsTheValuesAndSaysWhy() = runBlocking {
        val m = SecretCardModel(request)
        m.type("API_KEY", "sk-test")
        val res = m.submit { _, _ -> throw HqUnavailable("down", status = 503, serverMessage = "host is not available") }
        assertNull(res)
        assertEquals("sk-test", m.values["API_KEY"])
        assertEquals("host is not available", m.error)
        assertFalse(m.busy)
    }

    @Test fun aGoneRequestDropsTheValues() = runBlocking {
        val m = SecretCardModel(request)
        m.type("API_KEY", "sk-test")
        m.submit { _, _ -> throw HqUnavailable("gone", status = 410) }
        assertTrue(m.values.isEmpty())
        assertEquals("Failed to deliver secrets", m.error)
    }

    @Test fun cancelClearsAndReturnsTheResolution() = runBlocking {
        val m = SecretCardModel(request)
        m.type("API_KEY", "sk-test")
        val res = m.cancel { SecretResolution(SECRET_CANCELLED, it, emptyList(), "studio:app/.env.local") }
        assertEquals(SECRET_CANCELLED, res?.status)
        assertTrue(m.values.isEmpty())
    }

    @Test fun receiptsNameTheVariablesAndTheTargetNeverAValue() {
        assertEquals("Delivered API_KEY, HOOK -> studio:app/.env.local (not saved in chat)", SecretWords.receipt(delivered.copy(varsDelivered = listOf("API_KEY", "HOOK"))))
        assertEquals("Cancelled secret request for studio:app/.env.local", SecretWords.receipt(SecretResolution(SECRET_CANCELLED, "sr-1", emptyList(), "studio:app/.env.local")))
        assertEquals("Expired secret request for x", SecretWords.receipt(SecretResolution("expired", "sr-1", emptyList(), "x")))
    }

    @Test fun aChatShowsItsOwnRequestsAndThoseTiedToNone() {
        val other = request.copy(requestId = "sr-2", threadId = "t-2")
        val loose = request.copy(requestId = "sr-3", threadId = null)
        assertEquals(listOf("sr-1", "sr-3"), secretsOfChat(listOf(request, other, loose), "t-1").map { it.requestId })
        assertTrue(secretsOfChat(listOf(request), null).isEmpty())
    }
}
