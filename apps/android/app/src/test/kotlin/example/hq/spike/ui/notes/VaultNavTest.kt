package example.hq.spike.ui.notes

import example.hq.spike.data.HqClient.NoteItem
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The rules behind the path bar, previous and next, folder order and the All pins page. */
class VaultNavTest {
    private fun item(path: String) = NoteItem(path, "", "", "", true)

    @Test fun theTopFolderIsCalledVaultAndEveryFolderAboveIsOneTapAway() {
        val crumbs = VaultNav.crumbs("Notebooks/Projects/Agent-HQ", "Vault")
        assertEquals(listOf("Vault", "Projects", "Agent-HQ"), crumbs.map { it.name })
        assertEquals(listOf("Notebooks", "Notebooks/Projects", "Notebooks/Projects/Agent-HQ"), crumbs.map { it.folder })
    }

    @Test fun aFolderOutsideNotebooksKeepsItsOwnName() {
        assertEquals(listOf("_system"), VaultNav.crumbs("_system", "Vault").map { it.name })
        assertTrue(VaultNav.crumbs("", "Vault").isEmpty())
    }

    @Test fun aNoteAtTheTopOfTheVaultHasNoPath() {
        assertEquals("", VaultNav.folderOf("SOUL.md"))
        assertEquals("Notebooks", VaultNav.folderOf("Notebooks/Open matters.md"))
        assertEquals("Notebooks/Projects", VaultNav.folderOf("Notebooks/Projects/Plan.md"))
    }

    @Test fun aShortPathShowsEveryNameAndTheLastOneIsThePageWhenOnAFolder() {
        val bar = VaultNav.bar(VaultNav.crumbs("Notebooks/Projects/Agent-HQ", "Vault"), lastIsCurrent = true)
        assertEquals(3, bar.size)
        assertEquals(false, (bar[1] as BarItem.Name).current)
        assertEquals(true, (bar[2] as BarItem.Name).current)
        val onNote = VaultNav.bar(VaultNav.crumbs("Notebooks/Projects/Agent-HQ", "Vault"), lastIsCurrent = false)
        assertEquals(false, (onNote[2] as BarItem.Name).current)
    }

    @Test fun aLongPathShowsTheFirstNameDotsAndTheLastAndTheDotsListTheMiddle() {
        val bar = VaultNav.bar(VaultNav.crumbs("Notebooks/Projects/Chamuka/Design/Boards/Phone", "Vault"), lastIsCurrent = true)
        assertEquals(3, bar.size)
        assertEquals("Vault", (bar[0] as BarItem.Name).crumb.name)
        assertEquals(listOf("Projects", "Chamuka", "Design", "Boards"), (bar[1] as BarItem.Gap).hidden.map { it.name })
        assertEquals("Phone", (bar[2] as BarItem.Name).crumb.name)
        // Every folder is still one tap: either shown, or in the list behind the dots.
        assertEquals("Notebooks/Projects/Chamuka/Design", (bar[1] as BarItem.Gap).hidden[2].folder)
    }

    @Test fun siblingsAreTheOtherFoldersWithTheSameParent() {
        val all = listOf("Notebooks", "Notebooks/Projects", "Notebooks/Projects/b-two", "Notebooks/Projects/A-one", "Notebooks/Projects/A-one/deep", "Notebooks/Inbox", "Notebooks/Projects/c")
        assertEquals(listOf("Notebooks/Projects/b-two", "Notebooks/Projects/c"), VaultNav.siblings("Notebooks/Projects/A-one", all))
        assertEquals(listOf("Notebooks/Inbox"), VaultNav.siblings("Notebooks/Projects", all))
        assertTrue(VaultNav.siblings("Notebooks", all).isEmpty())
    }

    private val notes = listOf("F/b.md", "F/a.md", "F/c.md", "F/d.md")
    private val times = mapOf("F/a.md" to "2026-12-01T10:00:00+00:00", "F/b.md" to "2026-12-04T10:00:00+00:00", "F/c.md" to "2026-12-04T10:00:00+00:00")

    @Test fun newestFirstIsTheDefaultOrderAndTiesAndUnknownTimesFallBackToName() {
        assertEquals(listOf("F/b.md", "F/c.md", "F/a.md", "F/d.md"), VaultNav.sorted(notes, times, FolderSort.Newest))
    }

    @Test fun aToZIgnoresCaseAndTimes() {
        assertEquals(listOf("F/a.md", "F/B.md", "F/c.md"), VaultNav.sorted(listOf("F/c.md", "F/B.md", "F/a.md"), times, FolderSort.AToZ))
    }

    @Test fun anHqThatSendsNoTimesStaysAToZEvenWhenNewestIsAsked() {
        assertEquals(listOf("F/a.md", "F/b.md", "F/c.md", "F/d.md"), VaultNav.sorted(notes, emptyMap(), FolderSort.Newest))
    }

    @Test fun previousAndNextFollowTheOrderTheFolderShows() {
        val order = VaultNav.sorted(notes, times, FolderSort.Newest)
        assertEquals(Neighbours("F/b.md", "F/a.md"), VaultNav.neighbours("F/c.md", order))
        assertEquals(Neighbours(null, "F/c.md"), VaultNav.neighbours("F/b.md", order))
        assertEquals(Neighbours("F/a.md", null), VaultNav.neighbours("F/d.md", order))
        assertEquals(false, VaultNav.neighbours("F/zzz.md", order).any)
    }

    @Test fun aPathThatNamesAKnownFolderOpensTheFolder() {
        val folders = listOf("Notebooks/Projects", "Notebooks/Projects/Agent-HQ")
        assertEquals("Notebooks/Projects/Agent-HQ", VaultNav.asFolder("Notebooks/Projects/Agent-HQ", folders))
        assertEquals("Notebooks/Projects", VaultNav.asFolder("Projects/", folders))
        assertEquals("Notebooks", VaultNav.asFolder("Notebooks", folders))
    }

    @Test fun aNoteOrAnUnknownPathIsNotAFolder() {
        val folders = listOf("Notebooks/Projects")
        assertNull(VaultNav.asFolder("Notebooks/Projects/Plan.md", folders))
        assertNull(VaultNav.asFolder("Notebooks/Nowhere", folders))
        assertNull(VaultNav.asFolder("", folders))
    }

    @Test fun pinsAreGroupedByProjectWithTheTopOfTheVaultLast() {
        val groups = VaultNav.pinGroups(
            listOf(
                item("Notebooks/Projects/Zeta/a.md"), item("Notebooks/Open matters.md"), item("Notebooks/Projects/Agent-HQ/b.md"),
                item("Notebooks/Projects/Agent-HQ/c.md"), item("Notebooks/Inbox/d.md"),
            ),
        )
        assertEquals(listOf("Agent-HQ", "Inbox", "Zeta", null), groups.map { it.folder })
        assertEquals(listOf("Notebooks/Projects/Agent-HQ/b.md", "Notebooks/Projects/Agent-HQ/c.md"), groups[0].notes.map { it.path })
        assertEquals(listOf("Notebooks/Open matters.md"), groups.last().notes.map { it.path })
    }

    @Test fun onlyFoldersAnoteCanLiveInAreOffered() {
        val all = listOf("Notebooks", "Notebooks/Projects", "Notebooks/_trash", "Notebooks/Projects/_hidden/x", "Notebooks/Inbox")
        assertEquals(listOf("Notebooks", "Notebooks/Projects", "Notebooks/Inbox"), movableFolders(all, "Notebooks/Zzz", ""))
        // The note's own folder is not a place to move it to, and the find box narrows the list.
        assertEquals(listOf("Notebooks/Inbox"), movableFolders(all, "Notebooks/Projects", "inb"))
        assertEquals(listOf("Notebooks", "Notebooks/Inbox"), movableFolders(all, "Notebooks/Projects", ""))
    }
}
