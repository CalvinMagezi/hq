package example.hq.spike.finance

import android.app.Application
import android.content.Context
import android.content.SharedPreferences
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(application = Application::class, sdk = [35])
class FinancePrefsTest {
    @Test fun enablingFinanceAgainRequiresFreshAutomaticImportOptIn() {
        val context = ApplicationProvider.getApplicationContext<Context>()
        val prefs = FinancePrefs(context)
        val observed = mutableListOf<Boolean>()
        val listener = SharedPreferences.OnSharedPreferenceChangeListener { _, _ ->
            observed += prefs.isAutoImportEnabled()
        }
        prefs.observe(listener)

        prefs.setEnabled(true)
        prefs.setAutoImportEnabled(true)
        assertTrue(observed.last())

        prefs.setEnabled(false)
        assertFalse(observed.last())
        prefs.setEnabled(true)
        assertFalse(FinancePrefs(context).isAutoImportEnabled())

        prefs.setAutoImportEnabled(true)
        assertEquals(true, observed.last())
        prefs.stopObserving(listener)
    }
}
