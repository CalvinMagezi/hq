package example.hq.spike.ui.chat

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

class SecretGuardTest {
    // Built from parts so no scanner reads this file as holding a real key.
    private val sk = "sk-" + "synthetic0123456789abcdefABCDEF"
    private val live = "pk_live_" + "synthetic0123456789abcd"
    private val gh = "ghp_" + "syntheticABCDEF0123456789abcdefABCDEF"
    private val slack = "xoxb-" + "0123456789-synthetic"
    private val jwt = "eyJhbGciOiJIUzI1NiJ9" + "." + "eyJzdWIiOiJzeW50aGV0aWMifQ" + "." + "c3ludGhldGljU2lnbmF0dXJl"
    private val bare = "Zk3Qx9Lm2Vb7Nc4Rt8Yp1Ws6Hd5Jf0Ga" + "Ke2"

    @Test fun commonKeyShapesAreFlagged() {
        listOf(
            "use $sk please",
            "key: $live",
            "my token $gh",
            "bot $slack",
            "Authorization: Bearer $jwt",
            "OPENAI_API_KEY" + "=abc123def456ghi789",
            "-----BEGIN " + "RSA PRIVATE KEY-----\nMIIE",
            "here it is $bare",
            "here it is " + "hqw_" + "0123456789abcdef".repeat(4),
            "use " + "MTIzNDU2Nzg5MDEyMzQ1Njc4" + ".AAAAAA." + "FakeToken0ForRedaction1Test2FakeToken3X",
        ).forEach { assertNotNull(it, SecretGuard.find(it)) }
    }

    @Test fun ordinaryTextPasses() {
        listOf(
            "Can you summarize the meeting notes from Tuesday and send them to Dana?",
            "The token: expired message appears after a day, and max_tokens: 4096 is fine.",
            "Set the password to something memorable, we will do it later.",
            "see https://example.com/Docs/Page/Section1234567890AbcdefGhijklmnop/index",
            "commit 3f2a9c1d8e7b6a5f4e3d2c1b0a9f8e7d6c5b4a39 fixed it",
            "id 123e4567-e89b-12d3-a456-426614174000 is the thread",
            "apps/hq-web/src/components/chat/ChatComposerWithAVeryLongName.tsx changed",
            "SKIP_TOKEN_CHECK=true and API_KEY=changeme",
        ).forEach { assertNull(it, SecretGuard.find(it)) }
    }

    @Test fun aHyphenatedNoteNamePasses() {
        listOf(
            "the spec is Topics-Design-and-Build-Spec-2026-12-04 in the vault",
            "(Settings-In-Chat-and-Devices-Build-Brief-2026-12-05)",
            "open Kitende-Fresh-Foods-Update-Q3-Report-2026, then send it",
            "see [[HQ-Edge-Mobile-Coding-Trial-and-Rust-Kotlin-Roadmap-2026-12-16]]",
            "Notebooks/Projects/Agent-HQ/Live-Eval-Scorecard-2026-12-27.md",
        ).forEach { assertNull(it, SecretGuard.find(it)) }
    }

    @Test fun randomPiecesJoinedByHyphensAreStillFlagged() {
        listOf(
            "key s887Mn5Ba7kWekr_rkJlZl5zEYzF3_5f3jGwuiy_PXk",
            "kQ9-xT2mP-vR7nL4-wB8cZ6-hY3dF5-jS1gN0aE",
            "Abc-Def-Ghi-Jkl-Mno-Pqr-Stu-Vwx-Yz1",
        ).forEach { assertNotNull(it, SecretGuard.find(it)) }
    }

    @Test fun theFindingPointsAtTheSecretSoItCanBeTakenOut() {
        val text = "before $sk after"
        val found = SecretGuard.find(text)!!
        assertEquals(sk, text.substring(found.start, found.end))
        assertEquals("before [removed] after", SecretGuard.without(text, found, "[removed]"))
    }

    @Test fun anAssignmentPointsAtTheValueNotTheName() {
        val text = "export STRIPE_SECRET" + "=abc123def456ghi789"
        val found = SecretGuard.find(text)!!
        assertEquals("abc123def456ghi789", text.substring(found.start, found.end))
    }

    private val pem = listOf("-----BEGIN " + "RSA PRIVATE KEY-----", "MIIEowIBAAKCAQEAsyntheticbodyline1", "abcdEFGH1234syntheticbodyline2==", "-----END " + "RSA PRIVATE KEY-----").joinToString("\n")

    @Test fun wholePemBlockIsRemoved() {
        assertEquals("before\n[x]\nafter", SecretGuard.withoutAll("before\n$pem\nafter", "[x]"))
        val cut = "-----BEGIN " + "PRIVATE KEY-----\nMIIEvQIBADANsynthetic\nabcdEFGH1234synthetic"
        assertEquals("[x]\n\nthanks", SecretGuard.withoutAll("$cut\n\nthanks", "[x]"))
    }

    @Test fun everySecretIsRemoved() {
        assertEquals(2, SecretGuard.findAll("a $sk b $gh c").size)
        assertEquals("a [x] b [x] c", SecretGuard.withoutAll("a $sk b $gh c", "[x]"))
    }

    @Test fun cardRequestIsAddedOnce() {
        val once = SecretGuard.withCardRequest("my key $sk", "[x]", "Ask me with a card.")
        assertEquals(once, SecretGuard.withCardRequest(once, "[x]", "Ask me with a card."))
    }

    @Test fun sentenceFinalBareTokenIsFlagged() {
        assertNotNull(SecretGuard.find("the key is $bare."))
        assertNotNull(SecretGuard.find("$bare. Thanks"))
        assertNull(SecretGuard.find("see $bare.pem now"))
    }
}
