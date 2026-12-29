package example.hq.spike.update

import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class UpdateLogicTest {
    init { UpdateLogic.repo = "example/hq" }

    private val sha = "a".repeat(64)
    private val url = "${UpdateLogic.APK_URL_PREFIX}v0.9.1-main.7/agent-hq-android.apk"

    private fun json(
        version: String = "0.9.1-main.7", code: String = "7", url: String = this.url, sha: String = this.sha, minSdk: String = "26",
    ) = """{"version":"$version","versionCode":$code,"url":"$url","sha256":"$sha","minSdk":$minSdk}"""

    @Test fun parsesAGoodManifest() {
        val m = UpdateLogic.parse(json())
        assertEquals(ChannelManifest("0.9.1-main.7", 7, url, sha, 26), m)
    }

    @Test fun ignoresTheHomeScreenEntryAnOlderAppDoesNotKnow() {
        val home = ""","home":{"versionCode":7,"url":"https://example.com/h.apk","sha256":"$sha","minSdk":26,"size":1}}"""
        val withHome = json().removeSuffix("}") + home
        assertEquals(UpdateLogic.parse(json()), UpdateLogic.parse(withHome))
    }

    @Test fun lowercasesTheHash() {
        assertEquals(sha, UpdateLogic.parse(json(sha = sha.uppercase()))?.sha256)
    }

    @Test fun refusesAUrlOutsideTheReleasePath() {
        assertNull(UpdateLogic.parse(json(url = "https://example.com/agent-hq-android.apk")))
        assertNull(UpdateLogic.parse(json(url = "http://github.com/example/hq/releases/download/v1/a.apk")))
        assertNull(UpdateLogic.parse(json(url = UpdateLogic.APK_URL_PREFIX + "v1/payload.zip")))
    }

    @Test fun refusesABadHashCodeOrSdk() {
        assertNull(UpdateLogic.parse(json(sha = "abc")))
        assertNull(UpdateLogic.parse(json(sha = "g".repeat(64))))
        assertNull(UpdateLogic.parse(json(code = "0")))
        assertNull(UpdateLogic.parse(json(minSdk = "0")))
    }

    @Test fun refusesMissingFieldsAndNonJson() {
        assertNull(UpdateLogic.parse("""{"version":"1"}"""))
        assertNull(UpdateLogic.parse("not json"))
        assertNull(UpdateLogic.parse(""))
    }

    @Test fun aBuildIsNewerOnlyByVersionCode() {
        val m = UpdateLogic.parse(json(code = "8"))!!
        assertEquals(UpdateVerdict.UpToDate, UpdateLogic.verdict(m, 8, 35))
        assertEquals(UpdateVerdict.UpToDate, UpdateLogic.verdict(m, 9, 35))
        assertEquals(UpdateVerdict.Available(m), UpdateLogic.verdict(m, 7, 35))
    }

    @Test fun anOlderAndroidIsToldWhy() {
        val m = UpdateLogic.parse(json(code = "8", minSdk = "30"))!!
        assertEquals(UpdateVerdict.NeedsNewerAndroid(30, m.version), UpdateLogic.verdict(m, 7, 28))
        assertEquals(UpdateVerdict.UpToDate, UpdateLogic.verdict(m, 8, 28))
    }

    @Test fun dueOncePerInterval() {
        val wait = UpdateLogic.CHECK_EVERY_MS
        assertTrue(UpdateLogic.due(0, 1000))
        assertFalse(UpdateLogic.due(1000, 1000 + wait - 1))
        assertTrue(UpdateLogic.due(1000, 1000 + wait))
        assertTrue(UpdateLogic.due(5000, 1000))
    }

    @Test fun stableFollowsLatestAndMainItsOwnRelease() {
        assertEquals("https://github.com/example/hq/releases/latest/download/android-channel.json", UpdateLogic.manifestUrl(UpdateChannel.Stable))
        assertEquals("${UpdateLogic.APK_URL_PREFIX}channel-main/android-channel.json", UpdateLogic.manifestUrl(UpdateChannel.Main))
        assertEquals(UpdateChannel.Stable, UpdateChannel.of(null))
        assertEquals(UpdateChannel.Stable, UpdateChannel.of("nightly"))
        assertEquals(UpdateChannel.Main, UpdateChannel.of("main"))
    }

    @Test fun everyStateHasWords() {
        val m = UpdateLogic.parse(json())!!
        val states = listOf(UpdateState.Idle, UpdateState.Checking, UpdateState.UpToDate, UpdateState.Available(m), UpdateState.NeedsNewerAndroid(30), UpdateState.Downloading, UpdateState.Installing, UpdateState.NeedsConfirm(m), UpdateState.Failed("No."))
        states.filter { it !is UpdateState.NeedsConfirm }.forEach { assertTrue(UpdateLogic.words(it).isNotBlank()) }
        // An install nobody is asked about never claims it waits for the owner.
        assertFalse("confirm" in UpdateLogic.words(UpdateState.Installing).lowercase())
        assertNotNull(UpdateLogic.words(UpdateState.Available(m)).takeIf { "0.9.1-main.7" in it })
    }

    @Test fun aStoppedOrBlockedInstallSaysWhatToDo() {
        assertEquals(UpdateState.UpToDate, UpdateLogic.installOutcome(android.content.pm.PackageInstaller.STATUS_SUCCESS, null))
        assertEquals(UpdateState.Failed(UpdateLogic.STOPPED), UpdateLogic.installOutcome(android.content.pm.PackageInstaller.STATUS_FAILURE_ABORTED, null))
        assertEquals(UpdateState.Failed(UpdateLogic.BLOCKED), UpdateLogic.installOutcome(android.content.pm.PackageInstaller.STATUS_FAILURE_BLOCKED, "x"))
        assertEquals(UpdateState.Failed("INSTALL_FAILED_X"), UpdateLogic.installOutcome(android.content.pm.PackageInstaller.STATUS_FAILURE, "INSTALL_FAILED_X"))
        assertEquals(UpdateState.Failed(UpdateLogic.NOT_INSTALLED), UpdateLogic.installOutcome(android.content.pm.PackageInstaller.STATUS_FAILURE, " "))
    }

    @Test fun noRepoMeansNoUpdates() {
        val was = UpdateLogic.repo
        try {
            UpdateLogic.repo = ""
            assertFalse(UpdateLogic.enabled())
            assertNull(UpdateLogic.parse(json()))
            UpdateLogic.repo = "not a repo"
            assertFalse(UpdateLogic.enabled())
        } finally {
            UpdateLogic.repo = was
        }
    }

    @Test fun openingTheAppAsksAgainOnlyOnceTheLastAnswerIsSixHoursOld() {
        val hour = 60L * 60 * 1000
        // The hub makes the first check; opening the app does not race it.
        assertFalse(UpdateLogic.foregroundDue(0, 1000))
        assertFalse(UpdateLogic.foregroundDue(1000, 1000 + 6 * hour - 1))
        assertTrue(UpdateLogic.foregroundDue(1000, 1000 + 6 * hour))
        // A clock set back counts as old, as the daily check does.
        assertTrue(UpdateLogic.foregroundDue(1000, 500))
    }

    @Test fun anInstallThatGoesQuietEndsItsWait() {
        val minute = 60L * 1000
        val t = 1_000_000L
        // No confirm asked: five minutes of silence, never sooner.
        assertFalse(UpdateLogic.installQuiet(t, t + 4 * minute, needsConfirm = false))
        assertTrue(UpdateLogic.installQuiet(t, t + 5 * minute, needsConfirm = false))
        // A confirm waiting for the owner's tap gets half an hour.
        assertFalse(UpdateLogic.installQuiet(t, t + 29 * minute, needsConfirm = true))
        assertTrue(UpdateLogic.installQuiet(t, t + 30 * minute, needsConfirm = true))
    }

    @Test fun aWaitThatCannotBeMeasuredIsNotKept() {
        // Nothing saved, or a clock moved back: the wait ends instead of lasting for ever.
        assertTrue(UpdateLogic.installQuiet(0, 5_000, needsConfirm = false))
        assertTrue(UpdateLogic.installQuiet(9_000, 5_000, needsConfirm = true))
    }

    @Test fun aSessionLeftByAnEarlierRunIsDroppedAtStart() {
        val t = 1_000_000L
        assertFalse(UpdateLogic.sessionStale(t, t + UpdateLogic.SESSION_FRESH_MS - 1))
        assertTrue(UpdateLogic.sessionStale(t, t + UpdateLogic.SESSION_FRESH_MS))
        assertTrue(UpdateLogic.sessionStale(0, t))
        assertTrue(UpdateLogic.sessionStale(t, t - 1))
    }

    @Test fun aDroppedManifestFetchIsAskedAgain() {
        val waits = ArrayList<Long>()
        var left = 2
        assertEquals("ok", UpdateLogic.retrying({ waits.add(it) }) { if (left-- > 0) throw java.io.IOException("drop") else "ok" })
        assertEquals(listOf(1_500L, 4_000L), waits)
        var asked = 0
        assertThrows(java.io.IOException::class.java) { UpdateLogic.retrying<String>({}) { asked++; throw java.io.IOException("down") } }
        assertEquals(3, asked)
    }

    @Test fun patchesAreReadAndOnlyTheOneForThisBuildIsUsed() {
        UpdateLogic.repo = "example/hq"
        val sha = "a".repeat(64)
        val base = "https://github.com/example/hq/releases/download/v1"
        val good = """{"from":10,"url":"$base/a.from-10.patch","size":100,"sha256":"$sha"}"""
        val elsewhere = """{"from":11,"url":"https://example.com/a.patch","size":100,"sha256":"$sha"}"""
        val m = UpdateLogic.parse(
            """{"version":"1","versionCode":12,"url":"$base/a.apk","sha256":"$sha","minSdk":26,"size":5000,"patches":[$good,$elsewhere,7]}""",
        )!!
        assertEquals(listOf(10L), m.patches.map { it.from })
        assertEquals(10L, UpdateLogic.patchFor(m.patches, 10, m.size)?.from)
        assertEquals(null, UpdateLogic.patchFor(m.patches, 9, m.size))
        assertEquals(null, UpdateLogic.patchFor(m.patches, null, m.size))
        assertEquals(null, UpdateLogic.patchFor(m.patches, 10, 100))
    }
}
