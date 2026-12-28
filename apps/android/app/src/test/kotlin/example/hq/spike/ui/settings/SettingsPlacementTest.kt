package example.hq.spike.ui.settings

import example.hq.spike.testing.testWords
import example.hq.spike.ui.shell.Links
import example.hq.spike.update.UpdateState
import java.time.Instant
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** Where every Settings page lives on the short Home, and that no old link lost its place. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class SettingsPlacementTest {
    private val now = Instant.parse("2026-11-13T12:00:00Z")

    @org.junit.Before fun english() = java.util.Locale.setDefault(java.util.Locale.ENGLISH)

    private fun phoneRows() = SettingsWords.PHONE_PAGES.map {
        val spec = SettingsWords.phoneSpec(it)
        HomeRow(it, spec.key, it.name, "On")
    }

    private fun home(snap: SettingsSnapshot = SettingsSnapshot()) = SettingsWords.home(testWords(), snap, now, phoneRows())

    /** Home's own Other devices row is the way in to Devices; the pages under it hang off it. Kept as a set so the reachability checks below read the same. */
    private val viaDevicesCard = setOf(SettingsPage.Devices)

    @Test fun homeIsThreeShortGroupsOfElevenRowsInTheBoardsOrder() {
        val groups = home()
        assertEquals(listOf(3, 3, 5), groups.map { it.rows.size })
        assertEquals(
            listOf("Other devices", "AI service and keys", "Updates", "Computer screens", "Send to devices", "Lockbox", "Permissions and privacy", "Background", "What HQ may do", "Backup and moving phones", "Technical details"),
            groups.flatMap { it.rows }.map { it.title },
        )
    }

    @Test fun theRowsHomeShowsAreTheOnesTheSpecListNames() {
        assertEquals(SettingsWords.ON_HOME_SPECS.map { it.key }, home().flatMap { it.rows }.map { it.key })
    }

    @Test fun everyPageIsReachableFromHomeDirectlyOrThroughAParent() {
        val onHome = home().flatMap { it.rows }.mapNotNull { it.page }.toSet() + viaDevicesCard
        fun reachable(p: SettingsPage): Boolean = p == SettingsPage.Home || p in onHome || SettingsRoutes.PARENT[p]?.let { it != p && reachable(it) } == true
        val orphans = SettingsPage.entries.filterNot(::reachable)
        assertEquals("pages nobody can reach: $orphans", emptyList<SettingsPage>(), orphans)
    }

    @Test fun aPageOneLevelDownIsNeverAHomeRow() {
        val onHome = home().flatMap { it.rows }.mapNotNull { it.page }.toSet()
        assertTrue(SettingsRoutes.PARENT.keys.none { it in onHome })
    }

    @Test fun everyParentIsOnHomeOrOneLevelDownFromSomethingThatIs() {
        val onHome = home().flatMap { it.rows }.mapNotNull { it.page }.toSet() + viaDevicesCard
        fun reachable(p: SettingsPage): Boolean = p in onHome || SettingsRoutes.PARENT[p]?.let(::reachable) == true
        assertTrue(SettingsRoutes.PARENT.values.all(::reachable))
    }

    @Test fun thePagesThatLeftHomeAreOneTapFromTheRowThatHoldsThem() {
        val holds = mapOf(
            SettingsPage.Privacy to SettingsWords.PRIVACY_PAGES,
            SettingsPage.Keys to listOf(SettingsPage.Spending),
            SettingsPage.Finance to listOf(SettingsPage.FinanceReview),
            SettingsPage.Safety to listOf(SettingsPage.Memory, SettingsPage.Suggests, SettingsPage.Topics, SettingsPage.Reminders, SettingsPage.Watches, SettingsPage.Origins, SettingsPage.Access),
            SettingsPage.Devices to listOf(SettingsPage.Messaging, SettingsPage.Computers),
        )
        holds.forEach { (parent, children) -> assertEquals(children.toSet(), SettingsRoutes.CHILDREN[parent].orEmpty().toSet()) }
    }

    @Test fun tasksAndHelpersLeftHomeButSearchStillOpensThem() {
        val keys = home().flatMap { it.rows }.map { it.key }
        assertTrue(WORK_TASKS_ROW !in keys && WORK_HELPERS_ROW !in keys)
        val index = SettingsIndex.build(testWords())
        assertTrue(SettingsSearch.results("tasks", index).any { it.rowKey == WORK_TASKS_ROW })
        assertTrue(SettingsSearch.results("helpers", index).any { it.rowKey == WORK_HELPERS_ROW })
        assertTrue(SettingsSearch.results("reminders", index).any { it.page == SettingsPage.Reminders })
    }

    @Test fun searchOpensTheScreensByWhatAPersonWantsToDo() {
        val index = SettingsIndex.build(testWords())
        listOf("screen", "unlock", "remote").forEach { assertTrue(it, SettingsSearch.results(it, index).any { r -> r.rowKey == SCREENS_ROW }) }
        assertTrue(SettingsSearch.results("lockbox", index).any { it.page == SettingsPage.Lockbox })
    }

    @Test fun keysSpeechAndConnectedToolsAreSectionsNotPages() {
        val names = SettingsPage.entries.map { it.name }
        assertTrue("StoredKeys" !in names && "Speech" !in names && "ConnectedTools" !in names)
        assertEquals(SettingsPage.Keys, SettingsRoutes.page("storedkeys"))
        assertEquals(SettingsPage.Assistant, SettingsRoutes.page("speech"))
        assertEquals(SettingsPage.Computers, SettingsRoutes.page("connectedtools"))
    }

    @Test fun everyOldSettingsLinkStillResolvesAndParses() {
        val old = listOf("home", "safety", "keys", "messaging", "devices", "spending", "about", "background", "keeprunning", "notifications", "origins", "connectedtools", "computers", "capturewidgets", "storedkeys", "update", "speech", "assistant", "calendar", "contacts", "finance", "suggests", "privacy", "memory", "topics", "reminders")
        old.forEach { name ->
            assertNotNull("$name resolves", SettingsRoutes.stack(name))
            assertEquals("$name parses as a link", name, Links.parse("hq://settings/$name")?.screen)
        }
    }

    @Test fun theNewNamesWork() {
        listOf("backup", "updates", "tools").forEach { assertNotNull(it, SettingsRoutes.stack(it)) }
        assertEquals(SettingsPage.About, SettingsRoutes.page("backup"))
        assertEquals(SettingsPage.Update, SettingsRoutes.page("updates"))
        assertEquals(SettingsPage.Update, SettingsRoutes.page("update"))
        assertEquals(SettingsPage.About, SettingsRoutes.page("about"))
        assertEquals(SettingsPage.Keys, SettingsRoutes.page("keys"))
    }

    @Test fun financeReviewHasFinanceAndPrivacyInItsBackStack() {
        assertEquals(
            listOf(SettingsPage.Privacy, SettingsPage.Finance, SettingsPage.FinanceReview),
            SettingsRoutes.stack("financereview"),
        )
    }

    @Test fun aNameIsReadWithoutRegardToCase() = assertEquals(SettingsPage.KeepRunning, SettingsRoutes.page("KeepRunning"))

    @Test fun keepRunningOpensWithBackgroundWorkUnderIt() {
        assertEquals(listOf(SettingsPage.Background, SettingsPage.KeepRunning), SettingsRoutes.stack("keeprunning"))
        assertEquals(listOf(SettingsPage.Safety, SettingsPage.Origins), SettingsRoutes.stack("origins"))
        assertEquals(emptyList<SettingsPage>(), SettingsRoutes.stack("home"))
        assertEquals(listOf(SettingsPage.Keys), SettingsRoutes.stack("keys"))
        assertNull(SettingsRoutes.stack("nope"))
    }

    @Test fun aPairingOrSetupPageHasNoLink() {
        assertNull(Links.parse("hq://settings/setupapp"))
        assertNull(Links.parse("hq://settings/pairapp"))
    }

    @Test fun everyStateLineIsFortyCharactersOrFewerWhateverHqSays() {
        val settings = JSONObject("""{"provider_keys":[{"name":"OpenRouter","configured":true}],"agent_host":{"hosts":["mac-mini","native"]}}""")
        val chat = JSONObject("""{"telegram":{"enabled":true,"token_set":true},"discord":{"enabled":false}}""")
        val github = JSONObject("""{"standing":"connected","owner":"example-owner"}""")
        val snaps = listOf(SettingsSnapshot(), SettingsSnapshot(settings = settings, chatApps = chat, github = github), SettingsSnapshot(github = JSONObject("""{"standing":"needs_install"}""")))
        snaps.forEach { snap ->
            val long = listOf(HomeRow(SettingsPage.Background, "background", "Background work", "x".repeat(80)))
            (SettingsWords.home(testWords(), snap, now, long, loaded = true, updates = "y".repeat(90) to false).flatMap { it.rows } + SettingsWords.accountRows(testWords(), snap) + SettingsWords.spendingRow(testWords(), snap)).forEach {
                assertTrue("${it.title}: ${it.status}", it.status.length <= SettingsWords.STATE_MAX)
            }
        }
    }

    @Test fun backgroundWorkCarriesWhatKeepRunningNeedsFixed() {
        val w = testWords()
        assertEquals("On · 1 to fix", SettingsWords.backgroundHome(w, true, 1))
        assertEquals("Only when I open the app · 2 to fix", SettingsWords.backgroundHome(w, false, 2))
        assertEquals(SettingsWords.backgroundWords(w, true), SettingsWords.backgroundHome(w, true, 0))
    }

    @Test fun computersAndToolsIsOneRowWithItsCount() {
        fun row(snap: SettingsSnapshot) = SettingsWords.accountRows(testWords(), snap).first { it.page == SettingsPage.Computers }
        val two = row(SettingsSnapshot(settings = JSONObject("""{"agent_host":{"hosts":["a","b"]}}""")))
        assertEquals("Computers and tools", two.title)
        assertEquals("2 computers paired", two.status)
        assertEquals("No computer paired", row(SettingsSnapshot(settings = JSONObject("""{}"""))).status)
    }

    @Test fun homeSaysNotReadYetForTheRowsThatComeFromHqUntilItHasAsked() {
        val rows = SettingsWords.home(testWords(), SettingsSnapshot(), now, phoneRows(), loaded = false).flatMap { it.rows }
        assertEquals("Not read yet", rows.first { it.page == SettingsPage.Keys }.status)
        assertEquals("Not read yet", rows.first { it.page == SettingsPage.Safety }.status)
    }

    @Test fun rowsAndPageTitlesAgreeForTheFiveKnownMismatches() {
        val rows = (home().flatMap { it.rows } + SettingsWords.accountRows(testWords(), SettingsSnapshot())).associate { it.page to it.title }
        assertEquals("Backup and moving phones", rows[SettingsPage.About])
        assertEquals("Updates", rows[SettingsPage.Update])
        assertEquals("Computers and tools", rows[SettingsPage.Computers])
        val w = testWords()
        assertEquals("Allowed addresses", w.s(example.hq.spike.R.string.settings_origins_count))
        assertEquals("Allowed addresses", w.s(example.hq.spike.R.string.settings_page_origins))
        assertEquals("Calendar", w.s(example.hq.spike.R.string.cal_row_title))
        assertEquals("Computers and tools", w.s(example.hq.spike.R.string.settings_page_computers))
        assertEquals("Updates", w.s(example.hq.spike.R.string.upd_page_title))
    }

    @Test fun updatesSaysReadyOrAVersionAndWarnsOnlyWhenSomethingIsWrong() {
        val w = testWords()
        assertEquals("Ready · 1.2.0" to false, SettingsWords.updatesHome(w, UpdateState.Idle, "1.1.0", "1.2.0"))
        assertEquals("Version 1.1.0" to false, SettingsWords.updatesHome(w, UpdateState.UpToDate, "1.1.0", null))
        assertEquals("Needs a look" to true, SettingsWords.updatesHome(w, UpdateState.Failed("x"), "1.1.0", null))
        assertEquals("Needs a look" to true, SettingsWords.updatesHome(w, UpdateState.InstalledWithdrawn("1.1.0", null), "1.1.0", null))
    }

    @Test fun homeNeverStacksCardsAndTheUpdateCardYieldsToAnyWarning() {
        assertEquals(SettingsWords.HomeCard.Withdrawn, SettingsWords.homeCard(true, true))
        assertEquals(SettingsWords.HomeCard.Update, SettingsWords.homeCard(false, true))
        assertEquals(SettingsWords.HomeCard.None, SettingsWords.homeCard(false, false))
    }

    @Test fun everyRowIsInTheSearchIndexWhetherOrNotHomeShowsIt() {
        val indexedKeys = SettingsIndex.build(testWords()).filter { it.sectionTitle == null }.map { it.rowKey }
        assertEquals(SettingsWords.HOME_SPECS.map { it.key }, indexedKeys)
        assertTrue(home().flatMap { it.rows }.all { it.key in indexedKeys })
        assertEquals(28, indexedKeys.size)
    }

    @Test fun everyIndexedSectionHasAScrollTargetAndIsWiredInScreens() {
        val wired = SettingsIndex.SECTIONS.map { sec ->
            val target = SettingsScroll.target(sec.page, sec.sectionKey)
            assertTrue("${sec.page}/${sec.sectionKey} missing from SettingsScroll.MAP", target != ScrollTarget.Top)
            assertTrue("${sec.page}/$target not wired in WIRED_SECTION_TARGETS", (sec.page to target) in WIRED_SECTION_TARGETS)
            sec.page to target
        }.toSet()
        assertEquals(WIRED_SECTION_TARGETS, wired)
    }
}
