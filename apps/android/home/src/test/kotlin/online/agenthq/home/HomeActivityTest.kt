package online.agenthq.home

import android.app.Application
import android.app.KeyguardManager
import android.content.Context
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.pm.ApplicationInfo
import android.content.pm.LauncherActivityInfo
import android.content.pm.LauncherApps
import android.content.res.Configuration
import android.os.Looper
import android.os.Process
import androidx.compose.runtime.MutableState
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotDisplayed
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeLeft
import androidx.test.core.app.ApplicationProvider
import java.io.File
import java.util.concurrent.AbstractExecutorService
import java.util.concurrent.TimeUnit
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.util.ReflectionHelpers
import org.robolectric.util.ReflectionHelpers.ClassParameter.from

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [33], qualifiers = "w411dp-h914dp-420dpi")
class HomeActivityTest {
    @get:Rule val compose = createEmptyComposeRule()
    private val app = ApplicationProvider.getApplicationContext<Application>()
    private val launcher = shadowOf(app.getSystemService(LauncherApps::class.java))

    /** Work handed to the background, run when the test says so. */
    private class Later : AbstractExecutorService() {
        private val jobs = ArrayDeque<Runnable>()
        override fun execute(job: Runnable) { jobs += job }
        fun run() { while (jobs.isNotEmpty()) runOne() }
        fun runOne() { jobs.removeFirst().run(); shadowOf(Looper.getMainLooper()).idle() }
        override fun shutdown() = Unit
        override fun shutdownNow(): List<Runnable> = emptyList()
        override fun isShutdown() = false
        override fun isTerminated() = false
        override fun awaitTermination(timeout: Long, unit: TimeUnit) = true
    }

    private fun install(name: String, label: String = name) {
        val pkg = "com.example.$name"
        val activity = ActivityInfo().apply {
            packageName = pkg
            this.name = "$pkg.Main"
            nonLocalizedLabel = label
            applicationInfo = ApplicationInfo().apply { packageName = pkg; sourceDir = "/data/$pkg.apk" }
        }
        val states = Class.forName("android.content.pm.IncrementalStatesInfo")
        val inner = Class.forName("android.content.pm.LauncherActivityInfoInternal")
        val made = ReflectionHelpers.callConstructor(
            inner, from(ActivityInfo::class.java, activity),
            ReflectionHelpers.ClassParameter(
                states, ReflectionHelpers.callConstructor(states, from(Boolean::class.java, false), from(Float::class.java, 1f)),
            ),
        )
        val info = LauncherActivityInfo::class.java.declaredConstructors.first { it.parameterCount == 3 }
            .apply { isAccessible = true }.newInstance(app, Process.myUserHandle(), made) as LauncherActivityInfo
        launcher.addActivity(Process.myUserHandle(), info)
    }

    @Test fun theAppListIsReadAwayFromTheMainThreadAndOnlyTheNewestAskCounts() {
        install("maps", "Maps")
        val later = Later()
        val repository = LauncherRepository(app, later)
        repository.refresh()
        assertNull(repository.snapshot)
        var ready = 0
        repository.whenReady { ready++ }
        repository.refresh()
        later.run()
        val first = repository.snapshot
        assertEquals(listOf("Maps"), first?.apps?.map { it.label })
        assertEquals(1, ready)
        repository.refresh()
        later.run()
        assertSame("nothing changed, so nothing is drawn again", first, repository.snapshot)
        install("clock", "Clock")
        repository.refresh()
        later.run()
        assertEquals(listOf("Clock", "Maps"), repository.snapshot?.apps?.map { it.label })
        assertSame("an app that did not change keeps its icon", first?.apps?.single(), repository.snapshot?.apps?.last())
    }

    @Test fun aHomeJustStartedHasItsFavouritesBeforeTheWholeAppList() {
        install("maps", "Maps")
        install("clock", "Clock")
        File(app.filesDir, HomeFavouritesStore.FILE).writeText("com.example.maps/com.example.maps.Main")
        val later = Later()
        val repository = LauncherRepository(app, later)
        repository.refresh()
        later.runOne()
        assertNull(repository.snapshot)
        assertEquals(listOf("Maps"), repository.early?.apps?.map { it.label })
        later.run()
        assertNull("the whole list has taken over", repository.early)
        assertEquals(listOf("Clock", "Maps"), repository.snapshot?.apps?.map { it.label })
    }

    @Test fun homeStopsHidingThingsOnceTheLockScreenHasGone() {
        val keyguard = shadowOf(app.getSystemService(KeyguardManager::class.java))
        keyguard.setKeyguardLocked(true)
        Robolectric.buildActivity(HomeActivity::class.java).use { home ->
            home.setup()
            val heard = shadowOf(app).registeredReceivers.filter { it.intentFilter.hasAction(Intent.ACTION_USER_PRESENT) }
            // The unlock is sent by the system's lock screen app, which a private receiver never hears.
            assertEquals(listOf(true), heard.map { it.flags and Context.RECEIVER_NOT_EXPORTED == 0 })
            val session = ReflectionHelpers.getField<Any>(home.get(), "home")
            val locked = ReflectionHelpers.getField<MutableState<Boolean>>(session, "locked\$delegate")
            assertTrue(locked.value)
            // Android resumes home behind the lock screen and says nothing more until the window gets focus.
            keyguard.setKeyguardLocked(false)
            home.windowFocusChanged(true)
            assertFalse(locked.value)
        }
    }

    @Test fun anEmptyAnswerFromAndroidDoesNotEmptyTheHomeScreen() {
        val saved = HomeLayout.firstRun(listOf("com.example.maps/com.example.maps.Main"), emptyList()).encode()
        val file = File(app.filesDir, "home-layout.json").apply { writeText(saved) }
        val later = Later()
        LauncherRepository(app, later).refresh()
        later.run()
        assertEquals(saved, file.readText())
    }

    @Test fun turningThePhoneKeepsTheSearchAsItWas() {
        install("maps", "Maps")
        Robolectric.buildActivity(HomeActivity::class.java).use { home ->
            val before = home.setup().get()
            compose.waitUntil(5_000) { shadowOf(Looper.getMainLooper()).idle(); compose.onAllNodesWithText("Search").fetchSemanticsNodes().isNotEmpty() }
            compose.onNodeWithText("Search").performClick()
            compose.onNode(hasSetTextAction()).performTextInput("map")
            // Builds the activity again unless the manifest says it copes by itself, as a phone does.
            home.configurationChange(Configuration(app.resources.configuration).apply { orientation = Configuration.ORIENTATION_LANDSCAPE })
            assertSame(before, home.get())
            compose.onNodeWithText("map").assertIsDisplayed()
            compose.onNodeWithText("Maps").assertIsDisplayed()
        }
    }

    private fun shown(text: String) = compose.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty()

    private fun waitFor(text: String) = compose.waitUntil(5_000) {
        shadowOf(Looper.getMainLooper()).idle()
        shown(text)
    }

    @Test fun theLetterRailJumpsAndTheHomeButtonComesBackToToday() {
        for (letter in 'a'..'z') install("$letter", "${letter.uppercaseChar()} app")
        Robolectric.buildActivity(HomeActivity::class.java).use { home ->
            home.setup()
            waitFor("Search")
            compose.onNodeWithTag("home-pager").performTouchInput { swipeLeft() }
            waitFor("All apps")
            compose.onNodeWithTag("home-rail").performTouchInput { down(bottomCenter.copy(y = bottom - 1f)); up() }
            waitFor("Z app")
            compose.onNodeWithText("All apps").assertDoesNotExist()
            home.newIntent(Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_HOME))
            compose.waitForIdle()
            compose.onNodeWithTag("home-rail").assertIsNotDisplayed()
        }
    }

    @Test
    @Config(sdk = [33], qualifiers = "w1280dp-h800dp-land-xhdpi")
    fun aTabletListsAllAppsInColumns() {
        install("clock", "Clock")
        install("maps", "Maps")
        Robolectric.buildActivity(HomeActivity::class.java).use { home ->
            home.setup()
            waitFor("Search")
            compose.onNodeWithTag("home-pager").performTouchInput { swipeLeft() }
            waitFor("All apps")
            val clock = compose.onNodeWithText("Clock").fetchSemanticsNode().boundsInRoot
            val maps = compose.onNodeWithText("Maps").fetchSemanticsNode().boundsInRoot
            assertEquals("side by side", clock.top, maps.top)
            assertTrue(maps.left >= clock.right)
        }
    }

    @Test fun searchWorksOutASum() {
        install("maps", "Maps")
        Robolectric.buildActivity(HomeActivity::class.java).use { home ->
            home.setup()
            waitFor("Search")
            compose.onNodeWithText("Search").performClick()
            compose.onNode(hasSetTextAction()).performTextInput("250,000*1.18")
            waitFor("= 295,000")
        }
    }
}
