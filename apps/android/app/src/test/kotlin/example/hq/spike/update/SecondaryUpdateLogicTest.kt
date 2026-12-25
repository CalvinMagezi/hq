package example.hq.spike.update

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

class SecondaryUpdateLogicTest {
    init { UpdateLogic.repo = "example/hq" }

    private val apps = listOf(SecondaryPackage.Home, SecondaryPackage.Keys)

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
        val manifest = manifest(apps.joinToString(",") { entry(it) })
        assertEquals(apps.associateWith { SecondaryEntry(9, url(it), sha, 26, 1000) }, manifest.secondary)
    }

    @Test fun missingAndUnknownEntriesLeaveTheHubManifestIntact() {
        val plain = ChannelManifest("1.0", 9, hubUrl, sha, 26)
        assertEquals(plain, manifest())
        assertEquals(plain, manifest(entry(SecondaryPackage.Keys).replaceFirst("keys", "unknown")))
    }

    @Test fun malformedEntriesAreIgnoredIndependently() {
        for (pkg in apps) {
            val other = apps.single { it != pkg }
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
        for (pkg in apps) {
            val m = manifest(entry(pkg, minSdk = "30"))
            assertNotNull(UpdateLogic.secondaryOffer(m, pkg, 8, 30))
            assertNull(UpdateLogic.secondaryOffer(m, pkg, 8, 29))
            assertNull(UpdateLogic.secondaryOffer(m, pkg, 9, 35))
            assertNull(UpdateLogic.secondaryOffer(m, pkg, 10, 35))
            assertNull(UpdateLogic.secondaryOffer(m, pkg, null, 35))
        }
    }

    @Test fun blocksBothWithdrawnHubAndWithdrawnSecondaryBuilds() {
        for (pkg in apps) {
            for (withdrawn in listOf(9, 10)) {
                val m = manifest(entry(pkg, code = "10") + ""","withdrawn":[$withdrawn]""")
                assertNull(UpdateLogic.secondaryOffer(m, pkg, 8, 35))
            }
        }
    }

    @Test fun followsTheHubRolloutGate() {
        for (pkg in apps) {
            val m = manifest(entry(pkg) + ""","rollout":20""")
            assertNull(UpdateLogic.secondaryOffer(m, pkg, 8, 35, bucket = 20, ignoreRollout = false))
            assertNotNull(UpdateLogic.secondaryOffer(m, pkg, 8, 35, bucket = 19, ignoreRollout = false))
            assertNotNull(UpdateLogic.secondaryOffer(m, pkg, 8, 35, bucket = 20, ignoreRollout = true))
        }
    }

    @Test fun verifiesHashPackageAndVersionCodeAgainstEachEntry() {
        for (pkg in apps) {
            val other = apps.single { it != pkg }
            val entry = manifest(entry(pkg)).secondary.getValue(pkg)
            assertEquals(SecondaryRefusal.Hash, UpdateLogic.secondaryRefusal(pkg, "b".repeat(64), pkg.packageName, 9, entry))
            assertEquals(SecondaryRefusal.Package, UpdateLogic.secondaryRefusal(pkg, sha, other.packageName, 9, entry))
            assertEquals(SecondaryRefusal.Package, UpdateLogic.secondaryRefusal(pkg, sha, null, 9, entry))
            assertEquals(SecondaryRefusal.Version, UpdateLogic.secondaryRefusal(pkg, sha, pkg.packageName, 8, entry))
            assertNull(UpdateLogic.secondaryRefusal(pkg, sha.uppercase(), pkg.packageName, 9, entry))
        }
    }

    /** An app build 9 in the manifest, and an engine built after it. */
    private fun engine(code: Int = 12, minApp: Int? = 9) =
        """"engine":{"versionCode":$code,"url":"${url(SecondaryPackage.Engine)}","sha256":"$sha","minSdk":26,"size":1000${minApp?.let { ""","minApp":$it""" }.orEmpty()}}"""

    @Test fun anEngineWithoutItsOldestAppIsIgnored() {
        assertNull(manifest(engine(minApp = null)).secondary[SecondaryPackage.Engine])
        assertEquals(9L, manifest(engine()).secondary.getValue(SecondaryPackage.Engine).minApp)
    }

    @Test fun theEngineIsOfferedOnlyWhenTheAppItselfIsUpToDate() {
        val m = manifest(engine())
        assertNotNull(UpdateLogic.engineOffer(m, appCode = 9, installed = null, sdk = 33))
        assertNotNull(UpdateLogic.engineOffer(m, appCode = 9, installed = 11, sdk = 33))
        assertNull("the app has to be updated first", UpdateLogic.engineOffer(m, appCode = 8, installed = null, sdk = 33))
        assertNull("already on the phone", UpdateLogic.engineOffer(m, appCode = 9, installed = 12, sdk = 33))
        assertNull("the app is newer", UpdateLogic.engineOffer(m, appCode = 13, installed = null, sdk = 33))
        assertNull("the app update brings it", UpdateLogic.engineOffer(manifest(engine(code = 9)), appCode = 8, installed = null, sdk = 33))
        assertNull(UpdateLogic.engineOffer(manifest(engine() + ""","withdrawn":[12]"""), appCode = 9, installed = null, sdk = 33))
    }

    private fun auto(
        pkg: SecondaryPackage, allowed: Boolean = true, sdk: Int = 33, ours: Boolean = true, free: Boolean = true,
        visible: Boolean = false, hiddenSince: Long = 0, screenOn: Boolean = false, busy: Boolean = false, lastAutoAt: Long = 0,
    ) = UpdateLogic.secondaryAutoOk(pkg, allowed, sdk, ours, free, visible, hiddenSince, screenOn, busy, lastAutoAt, NOW)

    @Test fun updatesByItselfOnlyWhenNobodyWouldNotice() {
        for (pkg in SecondaryPackage.entries) {
            assertEquals(true, auto(pkg))
            assertEquals(false, auto(pkg, allowed = false))
            assertEquals(false, auto(pkg, sdk = 30))
            assertEquals(false, auto(pkg, ours = false))
            assertEquals(false, auto(pkg, free = false))
            assertEquals(false, auto(pkg, visible = true))
            assertEquals(false, auto(pkg, hiddenSince = NOW - 1_000))
        }
        for (pkg in apps) {
            assertEquals(false, auto(pkg, screenOn = true))
            assertEquals(true, auto(pkg, busy = true))
        }
        assertEquals("the screen does not matter to the engine", true, auto(SecondaryPackage.Engine, screenOn = true))
        assertEquals(false, auto(SecondaryPackage.Engine, busy = true))
        assertEquals(false, auto(SecondaryPackage.Engine, lastAutoAt = NOW - 1_000))
        assertEquals(true, auto(SecondaryPackage.Engine, lastAutoAt = NOW - UpdateLogic.AUTO_GAP_MS))
    }

    private companion object {
        const val NOW = 100_000_000L
    }

    @Test fun androidsReasonForARefusalIsKeptShort() {
        assertEquals("INSTALL_FAILED_INVALID_APK", UpdateLogic.reasonOf(4, "INSTALL_FAILED_INVALID_APK: failed to parse /data/app/x.tmp"))
        assertEquals("Package appears to be invalid", UpdateLogic.reasonOf(4, "Package appears\nto be invalid"))
        assertEquals(80, UpdateLogic.reasonOf(1, "x".repeat(200))!!.length)
        assertEquals("status 6", UpdateLogic.reasonOf(6, null))
        assertNull(UpdateLogic.reasonOf(0, "INSTALL_SUCCEEDED"))
    }

    @Test fun onlyAVeryNewSessionHoldsBackAnInstallThatStartsByItself() {
        assertTrue(UpdateLogic.keepSavedSession(alive = true, byItself = true, startedAt = 1_000, now = 2_000))
        assertFalse(UpdateLogic.keepSavedSession(alive = true, byItself = false, startedAt = 1_000, now = 2_000))
        assertFalse(UpdateLogic.keepSavedSession(alive = false, byItself = true, startedAt = 1_000, now = 2_000))
        assertFalse(UpdateLogic.keepSavedSession(alive = true, byItself = true, startedAt = 1_000, now = 1_000 + UpdateLogic.SESSION_FRESH_MS))
    }
}
