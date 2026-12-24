package example.hq.spike.update

import android.content.Context
import example.hq.spike.HubService
import example.hq.spike.bridge.BridgeSupervisor
import example.hq.spike.engine.HqBinary

/** Starts hq and the bridge again, from whichever hq is chosen now. The screen stays as it is. */
object HqRestart {
    fun now(context: Context) {
        HqBinary.choose(context)
        HubService.restartHq()
        BridgeSupervisor.restartBridge()
    }
}
