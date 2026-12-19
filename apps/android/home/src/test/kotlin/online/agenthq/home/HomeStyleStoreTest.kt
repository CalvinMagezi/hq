package online.agenthq.home

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class HomeStyleStoreTest {
    @get:Rule val folder = TemporaryFolder()

    @Test fun freshInstallsDefaultToMinimalAndSavedLayoutsDefaultToClassic() {
        val store = HomeStyleStore(folder.root)
        assertEquals(HomeStyle.Minimal, store.load(hasSavedLayout = false))
        assertEquals(HomeStyle.Classic, store.load(hasSavedLayout = true))

        File(folder.root, HomeStyleStore.STYLE_FILE).writeText("unknown")
        assertEquals(HomeStyle.Minimal, store.load(hasSavedLayout = false))
        assertEquals(HomeStyle.Classic, store.load(hasSavedLayout = true))
    }

    @Test fun switchingStylesKeepsTheSavedClassicLayoutAndPersistsTheChoice() {
        val layoutFile = File(folder.root, "home-layout.json")
        val classic = HomeLayout.firstRun(listOf("app"), emptyList()).addPage()
        assertTrue(LayoutStore(layoutFile).write(classic))
        val store = HomeStyleStore(folder.root)
        for (style in HomeStyle.entries) {
            assertTrue(store.save(style))
            assertEquals(style.name, File(folder.root, HomeStyleStore.STYLE_FILE).readText())
            assertEquals(style, HomeStyleStore(folder.root).load(hasSavedLayout = true))
            assertEquals(classic, LayoutStore(layoutFile).read())
        }
    }
}
