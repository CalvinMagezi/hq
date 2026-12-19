package example.hq.spike.update

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

class SecondaryUpdateLogicTest {
    init { UpdateLogic.repo = "example/hq" }

    private val sha = "a".repeat(64)
    private val hubUrl = "${UpdateLogic.APK_URL_PREFIX}v1/agent-hq-android.apk"
    private fun url(pkg: SecondaryPackage) = "${UpdateLogic.APK_URL_PREFIX}v1/${pkg.apkName}"

    private fun entry(
        pkg: SecondaryPackage,
        code: String = "9",
        url: String = url(pkg),
        sha: String = this.sha,
        minSdk: String = "26",
        size: String = "1000",
    ) = """"${pkg.manifestKey}":{"versionCode":$code,"url":"$url","sha256":"$sha","minSdk":$minSdk,"size":$size}"""

    private fun json(extra: String = "") =
        """{"version":"1.0","versionCode":9,"url":"$hubUrl","sha256":"$sha","minSdk":26${if (extra.isEmpty()) "" else ",$extra"}}"""

    private fun manifest(extra: String = "") = UpdateLogic.parse(json(extra))!!

    @Test fun parsesBothSecondaryEntries() {
        val manifest = manifest(SecondaryPackage.entries.joinToString(",") { entry(it) })
        assertEquals(SecondaryPackage.entries.associateWith { SecondaryEntry(9, url(it), sha, 26, 1000) }, manifest.secondary)
    }

    @Test fun missingAndUnknownEntriesLeaveTheHubManifestIntact() {
        val plain = ChannelManifest("1.0", 9, hubUrl, sha, 26)
        assertEquals(plain, manifest())
        assertEquals(plain, manifest(entry(SecondaryPackage.Keys).replaceFirst("keys", "unknown")))
    }

    @Test fun malformedEntriesAreIgnoredIndependently() {
        for (pkg in SecondaryPackage.entries) {
            val other = SecondaryPackage.entries.single { it != pkg }
            val bad = listOf(
                entry(pkg, url = "https://example.com/${pkg.apkName}"),
                entry(pkg, url = url(other)),
                entry(pkg, url = "${UpdateLogic.APK_URL_PREFIX}v1/../${pkg.apkName}"),
                entry(pkg, sha = "abc"),
                entry(pkg, code = "0"),
                entry(pkg, size = "0"),
                entry(pkg, size = "${UpdateLogic.APK_MAX_BYTES + 1}"),
                """"${pkg.manifestKey}":{"versionCode":9}""",
                """"${pkg.manifestKey}":"nope"""",
            )
            for (extra in bad) assertEquals(extra, manifest(entry(other)), manifest("${entry(other)},$extra"))
        }
    }

    @Test fun offersOnlyToOlderInstalledPackagesOnSupportedAndroid() {
        for (pkg in SecondaryPackage.entries) {
            val m = manifest(entry(pkg, minSdk = "30"))
            assertNotNull(UpdateLogic.secondaryOffer(m, pkg, 8, 30))
            assertNull(UpdateLogic.secondaryOffer(m, pkg, 8, 29))
            assertNull(UpdateLogic.secondaryOffer(m, pkg, 9, 35))
            assertNull(UpdateLogic.secondaryOffer(m, pkg, 10, 35))
            assertNull(UpdateLogic.secondaryOffer(m, pkg, null, 35))
        }
    }

    @Test fun blocksBothWithdrawnHubAndWithdrawnSecondaryBuilds() {
        for (pkg in SecondaryPackage.entries) {
            for (withdrawn in listOf(9, 10)) {
                val m = manifest(entry(pkg, code = "10") + ""","withdrawn":[$withdrawn]""")
                assertNull(UpdateLogic.secondaryOffer(m, pkg, 8, 35))
            }
        }
    }

    @Test fun followsTheHubRolloutGate() {
        for (pkg in SecondaryPackage.entries) {
            val m = manifest(entry(pkg) + ""","rollout":20""")
            assertNull(UpdateLogic.secondaryOffer(m, pkg, 8, 35, bucket = 20, ignoreRollout = false))
            assertNotNull(UpdateLogic.secondaryOffer(m, pkg, 8, 35, bucket = 19, ignoreRollout = false))
            assertNotNull(UpdateLogic.secondaryOffer(m, pkg, 8, 35, bucket = 20, ignoreRollout = true))
        }
    }

    @Test fun verifiesHashPackageAndVersionCodeAgainstEachEntry() {
        for (pkg in SecondaryPackage.entries) {
            val other = SecondaryPackage.entries.single { it != pkg }
            val entry = manifest(entry(pkg)).secondary.getValue(pkg)
            assertEquals(SecondaryRefusal.Hash, UpdateLogic.secondaryRefusal(pkg, "b".repeat(64), pkg.packageName, 9, entry))
            assertEquals(SecondaryRefusal.Package, UpdateLogic.secondaryRefusal(pkg, sha, other.packageName, 9, entry))
            assertEquals(SecondaryRefusal.Package, UpdateLogic.secondaryRefusal(pkg, sha, null, 9, entry))
            assertEquals(SecondaryRefusal.Version, UpdateLogic.secondaryRefusal(pkg, sha, pkg.packageName, 8, entry))
            assertNull(UpdateLogic.secondaryRefusal(pkg, sha.uppercase(), pkg.packageName, 9, entry))
        }
    }
}
