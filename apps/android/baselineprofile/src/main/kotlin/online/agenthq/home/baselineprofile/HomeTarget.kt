package online.agenthq.home.baselineprofile

import android.content.Intent
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.Until

internal const val HOME_ACTIVITY = "online.agenthq.home.HomeActivity"
internal const val UI_TIMEOUT_MS = 5_000L
private const val PAGER = "home-pager"

internal val homeApplicationId: String
    get() = checkNotNull(InstrumentationRegistry.getArguments().getString("homeApplicationId"))

// An explicit component avoids routing the HOME intent to the device's default launcher.
internal fun homeIntent(): Intent = Intent(Intent.ACTION_MAIN)
    .addCategory(Intent.CATEGORY_HOME)
    .setClassName(homeApplicationId, HOME_ACTIVITY)

internal fun UiDevice.awaitFirstPage() {
    check(wait(Until.hasObject(By.res(PAGER)), UI_TIMEOUT_MS)) { "Home page did not open" }
}

// A fresh install has no home role, so the activity would not open as the home screen without this.
internal fun UiDevice.claimHomeRole() {
    executeShellCommand("cmd role add-role-holder --user 0 android.app.role.HOME $homeApplicationId 0")
}
