package example.hq.spike.ui.usage

import android.app.Application
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import example.hq.spike.data.AFTER_RETURN_MS
import example.hq.spike.data.HqServices
import example.hq.spike.data.pollWhileShown
import example.hq.spike.data.HqUnavailable
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import org.json.JSONObject

/** What is left on the AI service HQ uses, and the model it answers with, read once a minute. */
class UsageViewModel(app: Application) : AndroidViewModel(app) {
    private val client = HqServices.get(app).client
    private val _chip = MutableStateFlow<BalanceChip?>(null)
    val chip: StateFlow<BalanceChip?> = _chip
    private val _line = MutableStateFlow<UsageLine?>(null)
    /** The line the Chat head shows under "HQ"; null until the server has said anything about usage. */
    val line: StateFlow<UsageLine?> = _line
    private val _snapshot = MutableStateFlow<UsageSnapshot?>(null)
    /** What the usage routes last answered, for the usage sheet and the More menu; null until one has. */
    val snapshot: StateFlow<UsageSnapshot?> = _snapshot
    private val _model = MutableStateFlow<String?>(null)
    val model: StateFlow<String?> = _model
    private var frozen = false
    private var lastSettings: JSONObject? = null

    init {
        viewModelScope.launch { pollWhileShown(POLL_MS, onReturnAfterMs = AFTER_RETURN_MS) { if (!frozen) refresh() } }
    }

    fun freeze(fixed: BalanceChip?, line: UsageLine? = null, snapshot: UsageSnapshot? = null) {
        frozen = true
        _chip.value = fixed
        _line.value = line
        _snapshot.value = snapshot
    }

    suspend fun refresh() {
        coroutineScope {
            // The model comes from the settings alone, so it shows the moment HQ answers: the Copilot quota call is slow and must not hold it back.
            val settingsCall = async { get("/api/settings") }
            val others = listOf("/api/usage/providers", "/api/copilot-usage", "/api/budgets").map { path -> async { get(path) } }
            val fresh = settingsCall.await()
            if (frozen) return@coroutineScope
            // A poll where the settings did not answer keeps the order and the model HQ was last seen with, so neither flickers for a minute.
            val settings = fresh ?: lastSettings
            lastSettings = settings
            UsageWords.activeModel(settings)?.let { _model.value = it }
            val rest = others.awaitAll()
            if (frozen || (fresh == null && rest.all { it == null })) return@coroutineScope
            val words = example.hq.spike.ui.shell.Words.of(getApplication())
            val snapshot = UsageSnapshot(settings, rest[0], rest[1], rest[2])
            _chip.value = UsageWords.chip(words, snapshot)
            _line.value = UsageWords.line(words, snapshot)
            _snapshot.value = snapshot
        }
    }

    private suspend fun get(path: String): JSONObject? = try { client.json(path) } catch (e: HqUnavailable) { null }

    private companion object {
        const val POLL_MS = 60_000L
    }
}
