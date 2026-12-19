package online.agenthq.home

import java.io.File

internal enum class HomeStyle { Minimal, Classic }

internal class HomeStyleStore(filesDir: File) {
    private val file = File(filesDir, STYLE_FILE)

    fun load(hasSavedLayout: Boolean): HomeStyle =
        runCatching { HomeStyle.valueOf(file.readText().trim()) }
            .getOrDefault(if (hasSavedLayout) HomeStyle.Classic else HomeStyle.Minimal)

    @Synchronized
    fun save(style: HomeStyle): Boolean = runCatching { writeAtomically(file, style.name) }.isSuccess

    companion object {
        const val STYLE_FILE = "home-style.txt"
    }
}
