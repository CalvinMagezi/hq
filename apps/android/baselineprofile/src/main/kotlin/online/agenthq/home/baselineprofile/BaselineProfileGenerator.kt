package online.agenthq.home.baselineprofile

import androidx.benchmark.macro.MacrobenchmarkScope
import androidx.benchmark.macro.junit4.BaselineProfileRule
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.uiautomator.By
import androidx.test.uiautomator.Direction
import androidx.test.uiautomator.Until
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

private const val PAGE_SWIPE_FRACTION = 0.8f
private const val PAGER = "home-pager"
private const val DRAWER = "home-drawer"

@RunWith(AndroidJUnit4::class)
class BaselineProfileGenerator {
    @get:Rule val baselineProfileRule = BaselineProfileRule()

    @Test
    fun startup() = baselineProfileRule.collect(homeApplicationId, includeInStartupProfile = true) {
        device.claimHomeRole()
        startActivityAndWait(homeIntent())
        device.awaitFirstPage()
    }

    @Test
    fun pagesAndDrawer() = baselineProfileRule.collect(homeApplicationId) {
        device.claimHomeRole()
        startActivityAndWait(homeIntent())
        device.awaitFirstPage()
        swipePager(Direction.RIGHT)
        device.waitForIdle()
        swipePager(Direction.LEFT)
        device.waitForIdle()
        swipePager(Direction.UP)
        check(device.wait(Until.hasObject(By.res(DRAWER)), UI_TIMEOUT_MS)) { "App drawer did not open" }
    }

    private fun MacrobenchmarkScope.swipePager(direction: Direction) {
        val pager = checkNotNull(device.wait(Until.findObject(By.res(PAGER)), UI_TIMEOUT_MS)) {
            "Home pager did not appear"
        }
        pager.swipe(direction, PAGE_SWIPE_FRACTION)
    }
}
