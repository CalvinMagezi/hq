package example.hq.spike.screen

import example.hq.spike.screen.ScreenRules.Field
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class ScreenRulesTest {
    private val own = "online.agenthq.app"

    private fun refused(front: List<String>, locked: Boolean = false) =
        assertThrows(ScreenRefusal::class.java) { ScreenRules.allow(false, locked, front, own) }.code

    @Test fun hqMayDriveOrdinaryAppsAndAndroidsOwnScreens() {
        for (app in listOf("com.android.chrome", "com.sec.android.app.launcher", "com.android.systemui", "com.android.settings")) {
            ScreenRules.allow(false, false, listOf(app), own)
        }
    }

    @Test fun hqIsKeptOutOfMoneyPasswordsItsOwnAppAndALockedPhone() {
        for (app in listOf("com.mtn.momo", "com.example.bank", "com.x8bit.bitwarden", "com.google.android.apps.authenticator2", own, "online.agenthq.keys", "online.agenthq.app.test")) {
            assertEquals(app, "screen_denied", refused(listOf("com.android.chrome", app)))
        }
        assertEquals("screen_denied", refused(listOf("com.android.chrome"), locked = true))
        // Nothing readable in front: not knowing is a no.
        assertEquals("screen_denied", refused(emptyList()))
    }

    @Test fun theOwnerIsKeptOutOfNothing() = ScreenRules.allow(true, true, listOf(own, "com.mtn.momo"), own)

    @Test fun onlyTheKeysThatLeaveAnAppSkipTheGuard() {
        for (key in listOf("back", "homescreen", "recents", "wake")) assertTrue(key, ScreenRules.leaves("key", key))
        assertTrue(!ScreenRules.leaves("key", "return"))
        assertTrue(!ScreenRules.leaves("tap", "back"))
    }

    @Test fun typingGoesWhereTheCursorIs() {
        assertEquals(Field("hello there", 11), ScreenRules.insert(Field("hello ", 6), "there"))
        assertEquals(Field("aXd", 2), ScreenRules.insert(Field("abcd", 1, 3), "X"))
        // A cursor a field reports past its end, or backwards, is put right.
        assertEquals(Field("abX", 3), ScreenRules.insert(Field("ab", 9), "X"))
        assertEquals(Field("aXd", 2), ScreenRules.insert(Field("abcd", 3, 1), "X"))
    }

    @Test fun editingKeysTakeWholeCharacters() {
        val face = "a😀"
        assertEquals(Field("a", 1), ScreenRules.edit(Field(face, face.length), "backspace"))
        assertEquals(Field("a", 1), ScreenRules.edit(Field(face, 1), "delete"))
        assertEquals(Field(face, 1), ScreenRules.edit(Field(face, face.length), "left"))
        assertEquals(Field("ab", 0), ScreenRules.edit(Field("ab", 0), "backspace"))
        assertEquals(Field("ab", 0, 2), ScreenRules.edit(Field("ab", 1), "select_all"))
        assertEquals(null, ScreenRules.edit(Field("ab", 1), "tab"))
    }
}
