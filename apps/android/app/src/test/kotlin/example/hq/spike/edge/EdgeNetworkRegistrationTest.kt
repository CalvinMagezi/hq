package example.hq.spike.edge

import android.content.Context
import android.net.ConnectivityManager
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import org.robolectric.shadows.ShadowConnectivityManager

@Implements(ConnectivityManager::class)
class RefusingConnectivityManagerShadow : ShadowConnectivityManager() {
    @Implementation
    override fun registerDefaultNetworkCallback(callback: ConnectivityManager.NetworkCallback) {
        throw SecurityException("callbacks restricted")
    }
}

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [33], shadows = [RefusingConnectivityManagerShadow::class])
class EdgeNetworkRegistrationTest {
    private val context: Context get() = ApplicationProvider.getApplicationContext()

    @Test
    fun failedRegistrationStaysOnlineAssumedAndNeverTellsDaemonOffline() {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
        val sent = mutableListOf<Boolean>()
        val controller = EdgeNetworkController(scope) { online -> sent += online }

        // No active validated network in the test shell, so a pre-registration emit would report offline.
        controller.start(context)

        assertTrue(controller.online.value)
        assertEquals(emptyList<Boolean>(), sent)
        scope.cancel()
    }
}
