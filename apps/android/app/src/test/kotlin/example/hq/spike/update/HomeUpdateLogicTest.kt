package example.hq.spike.update

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

class HomeUpdateLogicTest {
    init { UpdateLogic.repo = "example/hq" }

    private val sha = "a".repeat(64)
    private val hubUrl = "${UpdateLogic.APK_URL_PREFIX}v1/agent-hq-android.apk"
    private val homeUrl = "${UpdateLogic.APK_URL_PREFIX}v1/agent-hq-home-android.apk"

    private fun homeJson(code: String = "9", url: String = homeUrl, sha: String = this.sha, minSdk: String = "26", size: String = "1000") =
        """"home":{"versionCode":$code,"url":"$url","sha256":"$sha","minSdk":$minSdk,"size":$size}"""

    private fun json(extra: String = "") =
        """{"version":"1.0","versionCode":9,"url":"$hubUrl","sha256":"$sha","minSdk":26${if (extra.isEmpty()) "" else ",$extra"}}"""

    private fun manifest(extra: String = "") = UpdateLogic.parse(json(extra))!!

    @Test fun parsesAHomeEntry() {
        val h = manifest(homeJson()).home
        assertEquals(HomeEntry(9, homeUrl, sha, 26, 1000), h)
    }

    @Test fun noHomeEntryLeavesTheHubManifestAsItWas() {
        val plain = manifest()
        assertNull(plain.home)
        assertEquals(ChannelManifest("1.0", 9, hubUrl, sha, 26), plain)
    }

    @Test fun aMalformedHomeEntryIsIgnoredAndTheHubUpdateStays() {
        val bad = listOf(
            homeJson(url = "https://example.com/agent-hq-home-android.apk"),
            homeJson(url = "${UpdateLogic.APK_URL_PREFIX}v1/other.apk"),
            homeJson(sha = "abc"),
            homeJson(code = "0"),
            homeJson(size = "0"),
            homeJson(size = "${UpdateLogic.APK_MAX_BYTES + 1}"),
            """"home":{"versionCode":9}""",
            """"home":"nope"""",
        )
        for (extra in bad) assertEquals(extra, manifest(), manifest(extra))
    }

    @Test fun offersWhenInstalledHomeIsLower() {
        val m = manifest(homeJson())
        assertNotNull(UpdateLogic.homeOffer(m, 8, 35))
    }

    @Test fun offersNothingWhenEqualNewerOrNotInstalled() {
        val m = manifest(homeJson())
        assertNull(UpdateLogic.homeOffer(m, 9, 35))
        assertNull(UpdateLogic.homeOffer(m, 10, 35))
        assertNull(UpdateLogic.homeOffer(m, null, 35))
    }

    @Test fun offersNothingForAPhoneBelowTheHomeMinSdk() {
        assertNull(UpdateLogic.homeOffer(manifest(homeJson(minSdk = "30")), 8, 29))
    }

    @Test fun offersNothingWhenTheManifestIsWithdrawn() {
        assertNull(UpdateLogic.homeOffer(manifest(homeJson() + ""","withdrawn":[9]"""), 8, 35))
    }

    @Test fun followsTheRolloutGateLikeTheHub() {
        val m = manifest(homeJson() + ""","rollout":20""")
        assertNull(UpdateLogic.homeOffer(m, 8, 35, bucket = 50, ignoreRollout = false))
        assertNotNull(UpdateLogic.homeOffer(m, 8, 35, bucket = 10, ignoreRollout = false))
        assertNotNull(UpdateLogic.homeOffer(m, 8, 35, bucket = 50, ignoreRollout = true))
    }

    @Test fun refusesAFileWhoseHashIsNotTheSignedOne() {
        val h = manifest(homeJson()).home!!
        assertEquals(HomeRefusal.Hash, UpdateLogic.homeRefusal("b".repeat(64), UpdateLogic.HOME_PACKAGE, 9, h))
    }

    @Test fun refusesAnArchiveThatIsNotTheHomePackage() {
        val h = manifest(homeJson()).home!!
        assertEquals(HomeRefusal.Package, UpdateLogic.homeRefusal(sha, "online.agenthq.app", 9, h))
        assertEquals(HomeRefusal.Package, UpdateLogic.homeRefusal(sha, null, 9, h))
    }

    @Test fun refusesAnArchiveAtAnotherBuild() {
        val h = manifest(homeJson()).home!!
        assertEquals(HomeRefusal.Version, UpdateLogic.homeRefusal(sha, UpdateLogic.HOME_PACKAGE, 8, h))
    }

    @Test fun acceptsTheSignedFile() {
        val h = manifest(homeJson()).home!!
        assertNull(UpdateLogic.homeRefusal(sha.uppercase(), UpdateLogic.HOME_PACKAGE, 9, h))
    }
}
