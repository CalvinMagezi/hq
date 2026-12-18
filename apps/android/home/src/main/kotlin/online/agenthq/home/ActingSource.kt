package online.agenthq.home

import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flowOf

internal interface ActingSource {
    val acting: Flow<Boolean>
}

internal object NotActing : ActingSource {
    override val acting = flowOf(false)
}

internal class FakeActingSource(active: Boolean) : ActingSource {
    override val acting = flowOf(active)
}

internal fun actingChipStop(acting: Boolean, onStop: () -> Unit): (() -> Unit)? =
    onStop.takeIf { acting }
