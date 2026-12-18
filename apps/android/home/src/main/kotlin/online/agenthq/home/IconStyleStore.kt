package online.agenthq.home

import java.io.File

internal class IconStyleStore(filesDir: File) {
    private val file = File(filesDir, STYLE_FILE)

    fun load(): IconStyle =
        runCatching { IconStyle.valueOf(file.readText().trim()) }.getOrDefault(IconStyle.System)

    @Synchronized
    fun save(style: IconStyle): Boolean = runCatching { writeAtomically(file, style.name) }.isSuccess

    companion object {
        const val STYLE_FILE = "home-icon-style.txt"
    }
}
