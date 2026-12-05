package example.hq.spike.ui.notes

import example.hq.spike.data.HqClient.NoteItem
import example.hq.spike.data.Instants
import example.hq.spike.ui.chat.blocks.NoteRefs

/** How a folder lists its notes: the ones that changed last first (the default), or by name. */
enum class FolderSort { Newest, AToZ }

/** One name on the path bar: what it says and the folder it opens. */
data class Crumb(val name: String, val folder: String)

/** What the path bar draws: a name, or `…` standing for the names it left out. */
sealed interface BarItem {
    data class Name(val crumb: Crumb, val current: Boolean) : BarItem
    data class Gap(val hidden: List<Crumb>) : BarItem
}

/** The notes before and after the open one in its folder, in the order the folder page shows them. */
data class Neighbours(val previous: String?, val next: String?) {
    val any: Boolean get() = previous != null || next != null
}

/** A group of pinned notes on the All pins page: [folder] is the project or top folder, null for notes at the top of the Vault. */
data class PinGroup(val folder: String?, val notes: List<NoteItem>)

/** Where the open one is in the Vault, and where else you can go from here. Pure, so a test can pin each rule. */
object VaultNav {
    /** The folder every note sits under; the path bar calls it Vault. */
    const val ROOT = "Notebooks"

    /** Names shown before the middle ones fold into `…`. */
    const val MAX_NAMES = 3

    /** The folders from the top down to [folder], each with the name it is shown by. */
    fun crumbs(folder: String, rootName: String): List<Crumb> {
        val parts = folder.split('/').filter { it.isNotEmpty() }
        return parts.indices.map { i ->
            val name = if (i == 0 && parts[0] == ROOT) rootName else parts[i]
            Crumb(name, parts.take(i + 1).joinToString("/"))
        }
    }

    /** The folder a note sits in; empty for a note at the very top of the vault. */
    fun folderOf(notePath: String): String = notePath.substringBeforeLast('/', "")

    /**
     * What to draw for [all]: every name when it fits, else the first, `…` for the ones between, and the last. When
     * [lastIsCurrent] the last name is the page itself (a folder page), which does nothing when tapped.
     */
    fun bar(all: List<Crumb>, lastIsCurrent: Boolean): List<BarItem> {
        fun name(i: Int) = BarItem.Name(all[i], current = lastIsCurrent && i == all.lastIndex)
        if (all.size <= MAX_NAMES) return all.indices.map(::name)
        return listOf(name(0), BarItem.Gap(all.subList(1, all.lastIndex)), name(all.lastIndex))
    }

    /** The other folders directly beside [folder] (same parent), by name. The top folder has none. */
    fun siblings(folder: String, all: Collection<String>): List<String> {
        val parent = folder.substringBeforeLast('/', "")
        if (parent.isEmpty()) return emptyList()
        return all.filter { it != folder && it.substringBeforeLast('/', "") == parent }.sortedBy { it.lowercase() }
    }

    /** [notes] in the order the folder page shows them. A folder HQ gave no times for stays A to Z, whatever was asked. */
    fun sorted(notes: List<String>, mtimes: Map<String, String>, sort: FolderSort): List<String> {
        val byName = notes.sortedWith(compareBy({ NoteRefs.title(it).lowercase() }, { it }))
        if (sort == FolderSort.AToZ || mtimes.isEmpty()) return byName
        val times = byName.associateWith { Instants.parse(mtimes[it])?.toEpochMilli() ?: Long.MIN_VALUE }
        // Stable: equal times keep their A to Z order.
        return byName.sortedByDescending { times.getValue(it) }
    }

    /** The notes either side of [path] in [ordered]; null at an end, or when the note is not in the list. */
    fun neighbours(path: String, ordered: List<String>): Neighbours {
        val i = ordered.indexOf(path)
        if (i < 0) return Neighbours(null, null)
        return Neighbours(ordered.getOrNull(i - 1), ordered.getOrNull(i + 1))
    }

    /**
     * A link or a pinned path that names a folder, not a note: the folder it means, else null. Paths without `.md` that
     * are on HQ's folder list (with or without the leading Notebooks) open the folder, so they never land on "gone".
     */
    fun asFolder(path: String, folders: Collection<String>): String? {
        if (path.endsWith(".md", ignoreCase = true) || path.isEmpty()) return null
        val clean = path.trimEnd('/')
        return listOf(clean, "$ROOT/$clean").firstOrNull { it == ROOT || it in folders }
    }

    /** Pinned notes by the project or top folder they live in; groups by name, the notes at the top of the Vault last. */
    fun pinGroups(pinned: List<NoteItem>): List<PinGroup> {
        fun key(path: String): String? {
            val parts = path.removePrefix("$ROOT/").split('/')
            if (parts.size < 2) return null
            return if (parts[0].equals("Projects", ignoreCase = true) && parts.size > 2) parts[1] else parts[0]
        }
        val grouped = pinned.groupBy { key(it.path) }
        val named = grouped.entries.filter { it.key != null }.sortedBy { it.key?.lowercase() }.map { PinGroup(it.key, it.value) }
        return named + listOfNotNull(grouped[null]?.let { PinGroup(null, it) })
    }
}
