package example.hq.spike.notifs

import example.hq.spike.voice.ScreenContextRules
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class NotifCoreTest {
    private val own = "online.agenthq.app"
    private val denied: (String) -> Boolean = { ScreenContextRules.denied(it, own) }
    private fun facts(pkg: String, ongoing: Boolean = false, summary: Boolean = false, secret: Boolean = false) = NotifFacts(pkg, ongoing, summary, secret)
    private fun item(key: String, pkg: String = "com.whatsapp", convo: String = "Mum", whenMs: Long = 1_000, text: String = "hello") =
        NotifItem(key, pkg, convo, "Mum", text, whenMs, canReply = true)

    @Test fun denyListWinsForBanksWalletsMoneyPasswordsAuthenticatorsSystemAndLockScreen() {
        listOf(
            "com.stanbic.bank", "com.mtn.momo", "com.google.android.apps.walletnfcrel", "com.samsung.android.spay", "com.bitwarden.mobile",
            "org.keepassdroid", "com.google.android.apps.authenticator2", "com.android.systemui", "com.sec.android.app.launcher", own,
        ).forEach { assertFalse("$it must not be held", NotifCore.accept(facts(it), denied, emptySet())) }
    }

    @Test fun anOrdinaryChatAppIsHeld() {
        assertTrue(NotifCore.accept(facts("com.whatsapp"), denied, emptySet()))
        assertTrue(NotifCore.accept(facts("com.google.android.apps.messaging"), denied, emptySet()))
    }

    @Test fun mutedOngoingSummaryAndSecretNotificationsAreNotHeld() {
        assertFalse(NotifCore.accept(facts("com.whatsapp"), denied, setOf("com.whatsapp")))
        assertFalse(NotifCore.accept(facts("com.whatsapp", ongoing = true), denied, emptySet()))
        assertFalse(NotifCore.accept(facts("com.whatsapp", summary = true), denied, emptySet()))
        assertFalse(NotifCore.accept(facts("com.whatsapp", secret = true), denied, emptySet()))
    }

    @Test fun theDenyCheckRunsOnThePackageAloneBeforeAnyWordIsRead() {
        // accept() takes no text at all, so a denied app's words cannot reach it.
        val params = NotifCore::class.java.methods.first { it.name == "accept" }.parameterTypes.map { it.simpleName }
        assertEquals(listOf("NotifFacts", "Function1", "Set"), params)
    }

    @Test fun whileLockedNoWordIsHeldButCountsAndReplyTargetsAre() {
        val i = NotifCore.item("k", facts("com.whatsapp"), "Mum", "Mum", "secret words", 5, canReply = true, locked = true)
        assertEquals("", i.title); assertEquals("", i.text); assertEquals("", i.convo)
        assertTrue(i.canReply); assertEquals("k", i.key); assertEquals("com.whatsapp", i.pkg)
    }

    @Test fun wordsAreTrimmedAndClipped() {
        val i = NotifCore.item("k", facts("com.whatsapp"), null, "  hi  ", "x".repeat(5_000), 5, canReply = false, locked = false)
        assertEquals("hi", i.title)
        assertEquals(NotifCore.MAX_TEXT, i.text.length)
        assertEquals("", i.convo)
    }

    @Test fun blankingKeepsCountsAndDropsEveryWord() {
        val held = mapOf("a" to item("a"), "b" to item("b", pkg = "org.telegram.messenger"))
        val blank = NotifCore.blanked(held)
        assertEquals(NotifCore.counts(held.values), NotifCore.counts(blank.values))
        assertTrue(blank.values.all { it.title.isEmpty() && it.text.isEmpty() && it.convo.isEmpty() })
    }

    @Test fun countsGroupByAppAndRowsReadAppThenConversationThenNewestFirst() {
        val rows = listOf(item("1", whenMs = 1), item("2", whenMs = 9), item("3", pkg = "a.b", whenMs = 5), item("4", convo = "Dad", whenMs = 3))
        assertEquals(mapOf("a.b" to 1, "com.whatsapp" to 3), NotifCore.counts(rows))
        assertEquals(listOf("3", "4", "2", "1"), NotifCore.order(rows).map { it.key })
    }

    @Test fun oldRowsGoAfterSixHoursAndTheOldestGoPastTheCap() {
        val now = 10 * NotifCore.MAX_AGE_MS
        val old = item("old", whenMs = now - NotifCore.MAX_AGE_MS - 1)
        val edge = item("edge", whenMs = now - NotifCore.MAX_AGE_MS)
        assertEquals(setOf("edge"), NotifCore.prune(mapOf("old" to old, "edge" to edge), now).keys)
        val many = (1..NotifCore.MAX_ITEMS + 5).associate { "k$it" to item("k$it", whenMs = now - it) }
        val kept = NotifCore.prune(many, now)
        assertEquals(NotifCore.MAX_ITEMS, kept.size)
        assertTrue("k1" in kept && "k${NotifCore.MAX_ITEMS + 5}" !in kept)
    }

    @Test fun aRepeatedRequestIdNeverSendsTwiceAndABlankOneIsRefused() {
        val m = ReplyMemory(limit = 2)
        assertTrue(m.first("a")); assertFalse(m.first("a"))
        assertFalse(m.first(""))
        assertTrue(m.first("b")); assertTrue(m.first("c"))
        assertTrue("the oldest id is forgotten past the limit", m.first("a"))
    }

    @Test fun setupWalksSwitchThenAccessThenDone() {
        assertEquals(NotifSetupStep.TurnOnSwitch, NotifSetup.next(switchOn = false, granted = true))
        assertEquals(NotifSetupStep.OpenAccess, NotifSetup.next(switchOn = true, granted = false))
        assertEquals(NotifSetupStep.Done, NotifSetup.next(switchOn = true, granted = true))
        assertTrue(NotifSetup.needsRestrictedHint(33, installedFromStore = false))
        assertFalse(NotifSetup.needsRestrictedHint(33, installedFromStore = true))
        assertFalse(NotifSetup.needsRestrictedHint(31, installedFromStore = false))
    }

    @Test fun storeHoldsInMemoryAndForgetsOnClearBlankAndForget() {
        NotifStore.clear()
        val now = 1_000L
        NotifStore.put(item("a", whenMs = now), now)
        NotifStore.put(item("b", pkg = "org.telegram.messenger", whenMs = now), now)
        assertEquals(2, NotifStore.size())
        NotifStore.blank()
        assertEquals(2, NotifStore.size()); assertTrue(NotifStore.rows().all { it.text.isEmpty() })
        NotifStore.forget("org.telegram.messenger")
        assertEquals(mapOf("com.whatsapp" to 1), NotifStore.counts())
        NotifStore.remove("a"); assertEquals(0, NotifStore.size())
        NotifStore.put(item("c", whenMs = now), now); NotifStore.clear(); assertEquals(0, NotifStore.size())
    }

    @Test fun outcomeCodesAreMachineNames() {
        assertTrue(ReplyOutcome.entries.all { Regex("^[a-z_]+$").matches(it.code) })
    }
}
