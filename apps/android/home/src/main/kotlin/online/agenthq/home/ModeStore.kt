package online.agenthq.home

import java.io.File
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

internal enum class Mode { Normal, Focus, Meeting }

internal interface ModeSource {
    val mode: StateFlow<Mode>
    fun save(mode: Mode): Boolean
}

internal class ModeStore(filesDir: File) : ModeSource {
    private val file = File(filesDir, MODE_FILE)
    private val current = MutableStateFlow(load())
    override val mode = current.asStateFlow()

    fun load(): Mode = runCatching { Mode.valueOf(file.readText().trim()) }.getOrDefault(Mode.Normal)

    @Synchronized
    override fun save(mode: Mode): Boolean = runCatching {
        writeAtomically(file, mode.name)
        current.value = mode
    }.isSuccess

    companion object {
        internal const val MODE_FILE = "home-mode.txt"
    }
}
