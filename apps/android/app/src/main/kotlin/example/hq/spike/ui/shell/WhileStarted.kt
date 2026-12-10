package example.hq.spike.ui.shell

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.ProduceStateScope
import androidx.compose.runtime.State
import androidx.compose.runtime.produceState
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.CoroutineScope

/**
 * A [LaunchedEffect] for a loop that reads HQ or counts a clock for a screen. The activity's composition stays alive while the app is in
 * the background, and a plain effect keeps running there, so a page left open would ask HQ and wake the phone all night. This one runs
 * only while the activity is started, begins again from the top when the app comes back, and stops when [key1] or [key2] changes.
 */
@Composable
fun LaunchedWhileStarted(key1: Any?, key2: Any? = null, block: suspend CoroutineScope.() -> Unit) {
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(key1, key2, lifecycle) { lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED, block) }
}

/** [produceState] with the same rule: the producer's loop (a countdown, usually) runs only while the activity is started. */
@Composable
fun <T> produceStateWhileStarted(initialValue: T, key: Any?, producer: suspend ProduceStateScope<T>.() -> Unit): State<T> {
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    return produceState(initialValue, key, lifecycle) {
        val scope = this
        lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) { scope.producer() }
    }
}
