package online.agenthq.home

import java.io.File

/** The apps the owner pinned to the scrolling part of the Minimal dock, in the order the owner keeps them. */
internal data class HomeFavourites(val ids: List<String> = emptyList()) {
    operator fun contains(id: String): Boolean = id in ids

    fun toggle(id: String): HomeFavourites = copy(ids = if (id in ids) ids - id else ids + id)

    /**
     * Puts [id] where [target] is now. Both are ids rather than positions, because the dock skips
     * apps that are not installed, so what the owner sees is not numbered like the file.
     */
    fun move(id: String, target: String): HomeFavourites {
        val to = ids.indexOf(target)
        if (id == target || to < 0 || id !in ids) return this
        return copy(ids = (ids - id).toMutableList().apply { add(to, id) })
    }

    /** Installed favourites only. An app that is gone stays in the file, so a reinstall brings it back. */
    fun <T> resolve(installed: Map<String, T>): List<T> = ids.mapNotNull(installed::get)

    fun encode(): String = ids.joinToString("\n")

    companion object {
        fun decode(text: String): HomeFavourites =
            HomeFavourites(text.lineSequence().map(String::trim).filter(String::isNotEmpty).distinct().toList())
    }
}

internal class HomeFavouritesStore(filesDir: File) {
    private val file = File(filesDir, FILE)

    fun load(): HomeFavourites = runCatching { HomeFavourites.decode(file.readText()) }.getOrDefault(HomeFavourites())

    @Synchronized
    fun save(favourites: HomeFavourites): Boolean = runCatching { writeAtomically(file, favourites.encode()) }.isSuccess

    companion object {
        const val FILE = "home-favourites.txt"
    }
}
