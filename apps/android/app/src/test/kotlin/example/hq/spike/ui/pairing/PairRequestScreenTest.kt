package example.hq.spike.ui.pairing

import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

@RunWith(RobolectricTestRunner::class)
class PairRequestScreenTest {
    @Test fun aNoticeWhoseRequestHasEndedOpensNoDeadScreen() {
        val vm = PairingViewModel(ApplicationProvider.getApplicationContext())
        vm.showRequest()
        assertEquals(PairingScreen.Home, vm.ui.value.screen)
    }
}
