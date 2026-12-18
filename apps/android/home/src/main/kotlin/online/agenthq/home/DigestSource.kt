package online.agenthq.home

import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flowOf

internal interface DigestSource {
    val rows: Flow<DigestState>
}

internal sealed interface DigestState {
    object Unavailable : DigestState
    data class Counts(val perApp: List<AppCount>) : DigestState
    data class Rows(val groups: List<DigestGroup>) : DigestState
}

internal data class AppCount(val appName: String, val count: Int)
internal data class DigestGroup(val appName: String, val titles: List<String>)

internal object NoDigestSource : DigestSource {
    override val rows: Flow<DigestState> = flowOf(DigestState.Unavailable)
}

internal class FakeDigestSource(state: DigestState) : DigestSource {
    override val rows: Flow<DigestState> = flowOf(state)
}
