package example.hq.spike.ui.helpers

import example.hq.spike.data.HqClient
import example.hq.spike.data.HqClient.EdgeRun
import example.hq.spike.data.HqClient.HelperRow
import java.time.LocalDateTime
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import example.hq.spike.testing.testWords
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class HelperWordsTest {
    private val w get() = testWords()

    private val now = LocalDateTime.of(2026, 10, 21, 12, 0, 0)

    private fun row(
        status: String = "running", agent: String = "working", label: String = "", goal: String? = null, harness: String = "claude-code", host: String = "mac-mini",
        reachable: Boolean = true, alive: Boolean? = true, detail: String? = null, seen: String = "2026-10-21 11:58:00", created: String = "2026-10-21 11:48:00", task: String? = null,
    ) = HelperRow("h1", harness, label, host, "/Users/example/hq-orch-probe", status, agent, seen, created, goal, task, alive, reachable, detail, false)

    @Test fun theTitleIsTheJobAndNeverTheFolder() {
        assertEquals("Fix the backup script", HelperWords.title(w, row(label = "Fix the backup script", goal = "ignored")))
        assertEquals("Print ready then done", HelperWords.title(w, row(goal = "Print ready then done")))
        assertEquals("Phone sign-in", HelperWords.title(w, row(task = "Phone sign-in")))
        assertEquals("Claude helper", HelperWords.title(w, row()))
        assertEquals("Codex helper", HelperWords.title(w, row(harness = "codex")))
    }

    @Test fun aLongGoalIsCutAndOnlyItsFirstLineIsUsed() {
        val long = "word ".repeat(40).trim() + "\nsecond line"
        val title = HelperWords.title(w, row(goal = long))
        assertTrue(title.length <= 81)
        assertFalse(title.contains("second"))
        assertTrue(title.endsWith("…"))
    }

    @Test fun theStateComesFromStatusAndWhatTheComputerSaid() {
        assertEquals(HelperState.NeedsOk, HelperWords.state(row(agent = "blocked")))
        assertEquals(HelperState.Working, HelperWords.state(row(agent = "working")))
        assertEquals(HelperState.Ready, HelperWords.state(row(agent = "idle")))
        assertEquals(HelperState.Offline, HelperWords.state(row(agent = "unknown", reachable = false, alive = null)))
        assertEquals(HelperState.Lost, HelperWords.state(row(alive = false)))
        assertEquals(HelperState.Finished, HelperWords.state(row(status = "exited")))
        assertEquals(HelperState.Stopped, HelperWords.state(row(status = "stopped")))
        assertEquals(HelperState.Lost, HelperWords.state(row(status = "orphaned")))
    }

    @Test fun aComputerThatIsDownIsNeverFinished() {
        val s = HelperWords.state(row(agent = "blocked", reachable = false, alive = null))
        assertEquals(HelperState.Offline, s)
        assertEquals("Computer offline", HelperWords.stateWords(w, s))
    }

    @Test fun namesAreInTheOwnersWords() {
        assertEquals("Claude", HelperWords.agentName(w, "claude-code"))
        assertEquals("Codex", HelperWords.agentName(w, "codex"))
        assertEquals("Open Code", HelperWords.agentName(w, "open-code"))
        assertEquals("your mac-mini", HelperWords.placeName(w, "mac-mini"))
        assertEquals("this phone", HelperWords.placeName(w, "local"))
        assertEquals("this phone", HelperWords.placeName(w, "native"))
    }

    private val editScreen = listOf(
        "╭────────────────────────────────────╮",
        "│ Edit file                          │",
        "│ Chat.dc.html                       │",
        "╰────────────────────────────────────╯",
        "Do you want to make this edit to Chat.dc.html?",
        "❯ 1. Yes",
        "  2. Yes, allow all edits during this session",
        "  3. No, and tell Claude what to do differently",
    )

    @Test fun anEditQuestionNamesTheFile() {
        val ask = HelperWords.blocked(editScreen)!!
        assertEquals(AskKind.Edit, ask.kind)
        assertEquals("Chat.dc.html", ask.subject)
        assertEquals("Claude wants to edit a file", HelperWords.askTitle(w, "Claude", ask))
        assertEquals("Wants to edit one file: Chat.dc.html", HelperWords.askLine(w, ask))
        assertEquals("Allow once lets it change this file one time.", HelperWords.allowHint(w, ask))
        assertEquals("It changes this one file on your mac-mini, then carries on.", HelperWords.ifAllowed(w, ask, "your mac-mini"))
    }

    @Test fun aPathIsReducedToItsFileName() {
        val ask = HelperWords.blocked(listOf("Do you want to edit /Users/example/work/src/main.rs?"))!!
        // The owner sees the whole path: "hosts" could be /etc/hosts or a file of the same name in the project.
        assertEquals("/Users/example/work/src/main.rs", ask.subject)
        assertEquals("main.rs", HelperWords.fileName(ask))
        assertEquals("Wants to edit one file: /Users/example/work/src/main.rs", HelperWords.askLine(w, ask))
    }

    @Test fun aCreateQuestionAndACommandQuestionAreTold() {
        assertEquals(AskKind.Create, HelperWords.blocked(listOf("Do you want to create notes.md?"))!!.kind)
        val run = HelperWords.blocked(listOf("Bash command", "  rm -rf build", "Do you want to proceed?"))!!
        assertEquals(AskKind.Command, run.kind)
        assertEquals("Claude wants to run a command", HelperWords.askTitle(w, "Claude", run))
    }

    @Test fun anyOtherQuestionIsShownAsItWasAsked() {
        val ask = HelperWords.blocked(listOf("Which colour do you prefer?"))!!
        assertEquals(AskKind.Other, ask.kind)
        assertEquals("Which colour do you prefer?", HelperWords.askLine(w, ask))
        assertEquals("Codex has a question", HelperWords.askTitle(w, "Codex", ask))
    }

    @Test fun aScreenThatAsksNothingGivesNoQuestion() {
        assertNull(HelperWords.blocked(listOf("● Updating the build files", "  ⎿ Read build.gradle.kts")))
        assertNull(HelperWords.blocked(emptyList()))
    }

    @Test fun onlyTheEndOfTheScreenCounts() {
        val old = listOf("Do you want to edit old.txt?") + List(20) { "output line $it" }
        assertNull(HelperWords.blocked(old))
    }

    @Test fun theLastWordsHaveNoBoxDrawingOrBullets() {
        assertEquals("Updating the build files", HelperWords.lastWords(listOf("  ", "● Updating the build files", "")))
        assertEquals("Read build.gradle.kts", HelperWords.lastWords(listOf("x", "  ⎿ Read build.gradle.kts")))
        assertNull(HelperWords.lastWords(listOf("──────", "  ")))
    }

    @Test fun aBlockedCardShowsTheQuestionAndAnAnswerableOne() {
        val ask = HelperWords.blocked(editScreen)
        val c = HelperWords.card(w, row(agent = "blocked", label = "Move the build"), ask, now)
        assertEquals(HelperState.NeedsOk, c.state)
        assertEquals("Wants to edit one file: Chat.dc.html", c.line)
        assertEquals("12 min", c.time)
        assertEquals(ask, c.ask)
    }

    @Test fun aBlockedHelperWithNoReadableQuestionOffersNoAnswer() {
        val c = HelperWords.card(w, row(agent = "blocked"), null, now)
        assertEquals("Waiting for your answer", c.line)
        assertNull(c.ask)
    }

    @Test fun aWorkingCardPrefersWhatTheComputerSaidThenTheScreen() {
        assertEquals("Updating the build files", HelperWords.card(w, row(detail = "Updating the build files"), null, now, "from screen").line)
        assertEquals("from screen", HelperWords.card(w, row(), null, now, "from screen").line)
        assertEquals("Working", HelperWords.card(w, row(), null, now).line)
    }

    @Test fun finishedAndOfflineCardsSayWhenAndWhy() {
        val done = HelperWords.card(w, row(status = "exited", agent = "done", seen = "2026-10-21 09:55:00"), null, now)
        assertEquals("Finished 2 h ago", done.line)
        assertEquals("2 h ago", done.time)
        val off = HelperWords.card(w, row(reachable = false, alive = null, agent = "unknown"), null, now)
        assertEquals("HQ cannot reach your mac-mini right now", off.line)
    }

    @Test fun theListPutsWhatNeedsYouFirstAndKeepsTheServersOrderWithinAGroup() {
        val rows = listOf(
            row(status = "exited", agent = "done").copy(id = "old"), row(agent = "working").copy(id = "w"), row(agent = "blocked").copy(id = "b"),
            row(status = "stopped").copy(id = "s"), row(agent = "idle").copy(id = "r"),
        )
        val cards = rows.map { HelperWords.card(w, it, null, now) }.sortedWith(HelperWords.order)
        assertEquals(listOf("b", "w", "r", "old", "s"), cards.map { it.id })
    }

    @Test fun theFiltersCountTheRightCards() {
        val ui = HelpersUi(words = w,
            loaded = true, now = now,
            rows = listOf(row(agent = "blocked").copy(id = "a"), row().copy(id = "b"), row(status = "exited").copy(id = "c"), row(status = "stopped").copy(id = "d"), row(agent = "idle").copy(id = "e")),
        )
        assertEquals(5, ui.count(HelperFilter.All))
        assertEquals(1, ui.count(HelperFilter.Needs))
        assertEquals(1, ui.count(HelperFilter.Working))
        assertEquals(2, ui.count(HelperFilter.Finished))
    }

    @Test fun anArchivedHelperIsNotListed() {
        val ui = HelpersUi(words = w, loaded = true, now = now, rows = listOf(row().copy(archived = true), row().copy(id = "x")))
        assertEquals(listOf("x"), ui.cards.map { it.id })
    }

    @Test fun spansReadInMinutesHoursAndDays() {
        assertEquals("just now", HelperWords.span(w, "2026-10-21 11:59:40", now))
        assertEquals("12 min", HelperWords.span(w, "2026-10-21 11:48:00", now))
        assertEquals("3 h", HelperWords.span(w, "2026-10-21 08:30:00", now))
        assertEquals("2 d", HelperWords.span(w, "2026-10-19 11:00:00", now))
        assertNull(HelperWords.span(w, "not a time", now))
    }

    private fun bash(command: String, cursorOn: Int = 1) = listOf(
        "╭──────────────────────────────╮",
        "│ Bash command                 │",
        "│   $command                   │",
        "╰──────────────────────────────╯",
        "Do you want to proceed?",
        (if (cursorOn == 1) "❯ " else "  ") + "1. Yes",
        (if (cursorOn == 2) "❯ " else "  ") + "2. Yes, and don't ask again for similar commands",
        (if (cursorOn == 3) "❯ " else "  ") + "3. No, and tell Claude what to do differently",
    )

    @Test fun twoPromptsWithTheSameQuestionButADifferentCommandAreNotTheSame() {
        val a = HelperWords.blocked(bash("rm -rf build"))!!
        val b = HelperWords.blocked(bash("rm -rf /"))!!
        assertEquals(a.question, b.question)
        assertFalse(a.block == b.block)
        assertEquals(AnswerCheck.Changed, HelperWords.checkAnswer(a, bash("rm -rf /"), "enter"))
        assertEquals(AnswerCheck.Ok, HelperWords.checkAnswer(a, bash("rm -rf build"), "enter"))
    }

    @Test fun theCommandIsShownToTheOwner() {
        val ask = HelperWords.blocked(bash("rm -rf build"))!!
        assertEquals(AskKind.Command, ask.kind)
        assertTrue(ask.detail.any { it.contains("rm -rf build") })
        assertEquals("Wants to run a command", HelperWords.askLine(w, ask))
        assertTrue(HelperWords.askText(ask).contains("rm -rf build"))
    }

    @Test fun theCursorMovingMakesItADifferentDialog() {
        val ask = HelperWords.blocked(bash("ls"))!!
        assertEquals(AnswerCheck.Changed, HelperWords.checkAnswer(ask, bash("ls", cursorOn = 2), "esc"))
    }

    @Test fun onlyTheShortListOfPlainYesesCountsAsOnce() {
        listOf("Yes", "1. Yes", "Yes, proceed (y)", "Allow", "Allow once", "OK").forEach {
            assertTrue(it, HelperWords.enterMeansOnce(listOf("Do you want to proceed?", "❯ $it", "  No")))
        }
        listOf(
            "1. Yes, and auto-accept edits", "Yes, clear context (45% used) and auto-accept edits (shift+tab)", "Yes, and bypass permissions",
            "Yes, and remember this choice", "Yes, and don\u2019t ask again", "Yes, and don't ask again", "Yes, allow all edits during this session", "No, and tell Claude what to do differently",
        ).forEach { assertFalse(it, HelperWords.enterMeansOnce(listOf("Do you want to proceed?", "❯ $it", "  No"))) }
    }

    @Test fun aQualifierOnTheNextLineStillCounts() {
        val screen = listOf("Do you want to proceed?", "❯ 1. Yes, allow Claude to edit its own settings", "     for this session", "  2. No")
        assertEquals("1. Yes, allow Claude to edit its own settings for this session", HelperWords.highlightedOption(screen))
        assertFalse(HelperWords.enterMeansOnce(screen))
    }

    @Test fun optionsWithNoCursorToReadAreNotSafeForEnter() {
        val noCursor = listOf("Do you want to proceed?", "  1. Yes", "  2. Yes, and don't ask again", "  3. No")
        assertFalse(HelperWords.enterMeansOnce(noCursor))
        assertEquals(AnswerCheck.NoCursor, HelperWords.checkAnswer(HelperWords.blocked(noCursor), noCursor, "enter"))
        assertEquals(AnswerCheck.Ok, HelperWords.checkAnswer(HelperWords.blocked(noCursor), noCursor, "esc"))
        // Nothing at all to read the choice from: Enter is not safe either.
        assertFalse(HelperWords.enterMeansOnce(listOf("Which colour do you prefer?")))
    }

    @Test fun otherCursorGlyphsAreRead() {
        assertEquals("1. Yes", HelperWords.highlightedOption(listOf("Do you want to proceed?", "▶ 1. Yes", "  2. No")))
        assertEquals("1. Yes", HelperWords.highlightedOption(listOf("Do you want to proceed?", "● 1. Yes", "  2. No")))
        assertNull(HelperWords.highlightedOption(listOf("● Updating the build files", "  ⎿ Read it")))
    }

    @Test fun aPlanPromptIsAPlanNotACommand() {
        val ask = HelperWords.blocked(listOf("Here is the plan: move the build.", "Would you like to proceed?", "❯ 1. Yes, and auto-accept edits", "  2. No"))!!
        assertEquals(AskKind.Plan, ask.kind)
        assertEquals("Claude has a plan to approve", HelperWords.askTitle(w, "Claude", ask))
        assertFalse(HelperWords.enterMeansOnce(listOf("Would you like to proceed?", "❯ 1. Yes, and auto-accept edits", "  2. No")))
    }

    @Test fun aScreenThatNoLongerAsksIsNoPrompt() {
        val ask = HelperWords.blocked(bash("ls"))
        assertEquals(AnswerCheck.NoPrompt, HelperWords.checkAnswer(ask, listOf("● Running ls", "total 4"), "enter"))
        assertEquals(AnswerCheck.NoPrompt, HelperWords.checkAnswer(null, bash("ls"), "enter"))
    }

    @Test fun anAnsweredDialogStaysHiddenUntilTheScreenShowsAnother() {
        val one = HelperWords.blocked(bash("ls"))!!
        val two = HelperWords.blocked(bash("pwd"))!!
        val answered = mutableMapOf("h" to (one.block to 1_000L))
        assertEquals(emptyMap<String, BlockedPrompt>(), HelperWords.visibleAsks(mapOf("h" to one), answered, 2_000L))
        assertEquals(mapOf("h" to two), HelperWords.visibleAsks(mapOf("h" to two), answered, 2_000L))
        assertTrue(answered.isEmpty())
        val again = mutableMapOf("h" to (one.block to 1_000L))
        HelperWords.visibleAsks(emptyMap(), again, 2_000L)
        assertTrue(again.isEmpty())
    }

    @Test fun aLabelIsOneLineWithNoControlCharactersAndCutBetweenWholeCharacters() {
        assertEquals("Move the build", HelperWords.oneLineLabel("  Move the build\nthen test it"))
        assertEquals("a b", HelperWords.oneLineLabel("a\u0007 b"))
        val long = "\uD83D\uDE00".repeat(100)
        val cut = HelperWords.oneLineLabel(long)
        assertEquals(80, cut.codePointCount(0, cut.length))
        assertEquals("", HelperWords.oneLineLabel("\n\n"))
    }

    @Test fun aHelperWithNoNameIsGenericAndShowsItsFolder() {
        val nameless = row(label = "", goal = null, task = null).copy(cwd = "/Users/example/Documents/HQ/egress-probe 2026-10-19 1731/")
        val c = HelperWords.card(w, nameless, null, now)
        assertTrue(c.generic)
        assertEquals("Claude helper", c.title)
        assertEquals("egress-probe 2026-10-19 1731", c.folder)
        assertFalse(HelperWords.card(w, row(label = "Fix the backup"), null, now).generic)
        assertFalse(HelperWords.card(w, row(goal = "Print ready"), null, now).generic)
    }

    @Test fun aMissingKeyIsSaidInPlainWords() {
        val error = "host 'laptop' unreachable: no gate key at /data/user/0/example.hq.spike/files/hqhome/.hq/gate/laptop.key; make one with `hq host gate-key <host>`"
        assertEquals("This phone has no key to reach your laptop yet.", HelperWords.hostProblem(w, "laptop", error))
        assertEquals("HQ cannot reach your laptop right now.", HelperWords.hostProblem(w, "laptop", "connection refused"))
        assertEquals("HQ cannot reach your laptop right now.", HelperWords.hostProblem(w, "laptop", null))
        val offline = HelperWords.card(w, row(agent = "unknown", reachable = false, alive = null, host = "laptop", detail = error), null, now)
        assertEquals("This phone has no key to reach your laptop yet", offline.line)
        assertEquals("HQ cannot reach your mac-mini right now", HelperWords.card(w, row(agent = "unknown", reachable = false, alive = null), null, now).line)
    }

    @Test fun withOnlyThisPhoneListedTheSheetSaysToPairAComputer() {
        val phone = HqClient.HelperHost("local", reachable = false, error = "no host running")
        assertEquals("Helpers run on a computer, not on this phone. Pair one in Settings, Other devices.", HelperWords.noComputer(w, listOf(phone)))
        val laptop = HqClient.HelperHost("laptop", reachable = false, error = "connection refused")
        assertEquals("HQ cannot reach your laptop right now.", HelperWords.noComputer(w, listOf(phone, laptop)))
    }

    @Test fun theSheetWalksThroughPairingOnlyWhenNoComputerIsPaired() {
        val phone = HqClient.HelperHost("local", reachable = false, error = null)
        val laptop = HqClient.HelperHost("laptop", reachable = false, error = "connection refused")
        assertTrue(HelperWords.needsComputer(listOf(phone)))
        assertFalse(HelperWords.needsComputer(listOf(phone, laptop)))
        assertFalse(HelperWords.needsComputer(listOf(phone.copy(reachable = true))))
        assertFalse(HelperWords.needsComputer(emptyList()))
        assertFalse(HelperWords.needsComputer(null))
        assertTrue(HelperWords.PAIR_COMMAND.endsWith("--pair"))
    }

    @Test fun aRowWithNoLastSeenTimeUsesWhenItStarted() {
        val old = row(status = "stopped", agent = "idle", seen = "", created = "2026-10-19 10:00:00")
        val c = HelperWords.card(w, old, null, now)
        assertEquals("Stopped 2 d ago", c.line)
        assertEquals("2 d ago", c.time)
        assertEquals("2026-10-19 10:00:00", HelperWords.lastSeen(old))
        assertEquals("2026-10-21 11:58:00", HelperWords.lastSeen(row()))
    }

    @Test fun aLastSeenTimeThatIsNotATimeIsIgnored() {
        assertEquals("2026-10-19 10:00:00", HelperWords.lastSeen(row(seen = "null", created = "2026-10-19 10:00:00")))
        assertEquals("2026-10-19 10:00:00", HelperWords.lastSeen(row(seen = "soon", created = "2026-10-19 10:00:00")))
    }

    @Test fun theRealListShapeWithNullTimesGivesAnAgeForEveryRow() {
        val json = """{"sessions":[
            {"id":"h1","harness":"claude-code","label":"","host":"laptop","cwd":"/Users/example/Documents/HQ/kola-check","status":"stopped","agent_status":"idle","last_seen_at":null,"created_at":"2026-09-24 16:10:41","goal":null,"alive":false,"reachable":true,"archived":false},
            {"id":"h2","harness":"codex","label":"pilot","host":"laptop","cwd":"/work/p","status":"exited","agent_status":"done","last_seen_at":"2026-10-19 17:32:03","created_at":"2026-10-19 17:31:22","goal":"Prove it","task":null,"alive":null,"reachable":false,"detail":"host 'laptop' unreachable: no gate key at /x","archived":false}]}"""
        val rows = example.hq.spike.data.helperRows(json)
        assertEquals("", rows[0].lastSeenAt)
        assertNull(rows[0].goal)
        assertNull(rows[1].alive)
        val cards = rows.map { HelperWords.card(w, it, null, now) }
        assertEquals("Stopped 26 d ago", cards[0].line)
        assertEquals("26 d ago", cards[0].time)
        assertEquals("Finished 1 d ago", cards[1].line)
    }

    private fun decisionRows(decision: String) = example.hq.spike.data.helperRows(
        """{"sessions":[{"id":"h1","harness":"copilot","status":"running","agent_status":"blocked"$decision}]}""",
    )

    @Test fun anOpenDialogAlertIsReadFromTheList() {
        val d = decisionRows(""","decision":{"item_id":"abc","seq":4,"question":"Run npm test?","options":[{"id":1,"label":"Yes","remember":false,"typed":false},{"id":2,"label":"Yes, and remember","remember":true,"typed":false}]}""")[0].decision!!
        assertEquals("abc", d.itemId)
        assertEquals("val_abc", d.notificationId)
        assertEquals(4L, d.seq)
        assertEquals("Run npm test?", d.question)
        assertEquals(listOf("Yes", "Yes, and remember"), d.options.map { it.label })
        assertEquals(listOf(false, true), d.options.map { it.remember })
    }

    @Test fun aHelperWithNoDialogAlertHasNoDecision() {
        assertNull(decisionRows("")[0].decision)
        assertNull(decisionRows(""","decision":null""")[0].decision)
    }

    @Test fun aMalformedDecisionIsIgnoredAndDoesNotBreakTheList() {
        assertNull(decisionRows(""","decision":"x"""")[0].decision)
        assertNull(decisionRows(""","decision":{"seq":4}""")[0].decision)
        assertNull(decisionRows(""","decision":{"item_id":"abc"}""")[0].decision)
        assertNull(decisionRows(""","decision":{"item_id":"","seq":4}""")[0].decision)
        val odd = decisionRows(""","decision":{"item_id":"abc","seq":4,"options":["x",{"id":1,"label":"Yes"}]}""")[0].decision!!
        assertEquals(listOf("Yes"), odd.options.map { it.label })
    }

    @Test fun aHelperWithADecisionIsAnsweredThroughItsDialogAndOneWithoutFallsBackToTheScreen() {
        val rows = decisionRows(""","decision":{"item_id":"abc","seq":4,"options":[]}""") + listOf(row())
        assertEquals("val_abc", HelperWords.decisionFor(rows, "h1")?.notificationId)
        assertNull(HelperWords.decisionFor(rows, "nope"))
        assertNull(HelperWords.decisionFor(decisionRows(""), "h1"))
    }

    // A long command wraps over several rows: the head of it must be shown, and must be part of what is compared.
    private fun wrapped(head: String) = listOf(
        "Bash command",
        "  $head --flag-one --flag-two --flag-three",
        "  --flag-four --flag-five --flag-six --flag-seven",
        "  --flag-eight --flag-nine --flag-ten --flag-eleven",
        "  > /tmp/out.log",
        "Do you want to proceed?",
        "❯ 1. Yes",
        "  2. No",
    )

    @Test fun theWholeOfAWrappedCommandIsShownAndCompared() {
        val a = HelperWords.blocked(wrapped("rm -rf build"))!!
        assertEquals(5, a.detail.size)
        assertEquals("rm -rf build --flag-one --flag-two --flag-three", a.detail[1])
        val b = HelperWords.blocked(wrapped("rm -rf /"))!!
        assertFalse(HelperWords.sameDialog(a, b))
        assertEquals(AnswerCheck.Changed, HelperWords.checkAnswer(a, wrapped("rm -rf /"), "enter"))
        assertEquals(AnswerCheck.Ok, HelperWords.checkAnswer(a, wrapped("rm -rf build"), "enter"))
    }

    @Test fun aCardAnswersInlineOnlyWhenEverythingToDecideIsOnIt() {
        assertTrue(HelperWords.canAnswerInline(HelperWords.blocked(bash("ls -la"))!!))
        assertFalse(HelperWords.canAnswerInline(HelperWords.blocked(wrapped("rm -rf build"))!!))
        assertFalse(HelperWords.canAnswerInline(HelperWords.blocked(listOf("Would you like to proceed?", "❯ 1. Yes", "  2. No"))!!))
        assertTrue(HelperWords.canAnswerInline(HelperWords.blocked(editScreen)!!))
        val long = "/very/long/" + "folder/".repeat(30) + "file.txt"
        assertFalse(HelperWords.canAnswerInline(HelperWords.blocked(listOf("Do you want to edit $long?", "❯ 1. Yes", "  2. No"))!!))
        assertTrue(HelperWords.canAnswerInline(HelperWords.blocked(listOf("Which colour do you prefer?"))!!))
    }

    @Test fun aNoticeQuotesOnlyTheEndOfTheScreenAndStillMatchesALongerRead() {
        val notice = "Session s-1 on mac is blocked on a prompt or approval:\n----- session output -----\n${editScreen.takeLast(4).joinToString("\n")}\n----- end session output -----\nRead it with x"
        val quoted = HelperWords.excerptLines(notice)
        assertEquals(4, quoted.size)
        val shown = HelperWords.blocked(quoted)!!
        assertEquals(AnswerCheck.Ok, HelperWords.checkAnswer(shown, listOf("older output") + editScreen, "enter"))
        // The same question with different options is a different dialog.
        val other = editScreen.map { it.replace("2. Yes, allow all edits during this session", "2. Yes, and delete everything") }
        assertEquals(AnswerCheck.Changed, HelperWords.checkAnswer(shown, other, "enter"))
        assertEquals(emptyList<String>(), HelperWords.excerptLines("no markers here"))
    }

    @Test fun aReadThatIsNotLiveIsNeverUsed() {
        val ask = HelperWords.blocked(editScreen)
        assertEquals(AnswerCheck.NotLive, HelperWords.checkAnswer(ask, editScreen, "esc", live = false))
        assertTrue(HelperWords.checkWords(w, AnswerCheck.NotLive).isNotBlank())
        assertEquals("", HelperWords.checkWords(w, AnswerCheck.Ok))
    }

    @Test fun anAnsweredDialogComesBackAfterTheGraceIfItIsStillUp() {
        val one = HelperWords.blocked(bash("ls"))!!
        val answered = mutableMapOf("h" to (one.block to 0L))
        assertTrue(HelperWords.visibleAsks(mapOf("h" to one), answered, HelperWords.ANSWERED_GRACE_MS - 1).isEmpty())
        assertEquals(mapOf("h" to one), HelperWords.visibleAsks(mapOf("h" to one), answered, HelperWords.ANSWERED_GRACE_MS))
        assertTrue(answered.isEmpty())
    }

    @Test fun aParentheticalConditionIsNotAKeyHint() {
        listOf("Yes (don't ask again)", "Yes (for this session)", "Yes (always)").forEach {
            assertFalse(it, HelperWords.enterMeansOnce(listOf("Do you want to proceed?", "❯ 1. $it", "  2. No")))
        }
        assertTrue(HelperWords.enterMeansOnce(listOf("Do you want to proceed?", "❯ 1. Yes (y)", "  2. No (n)")))
    }

    @Test fun aLabelKeepsItsTrailingSpaceWhileItIsTypedAndLosesItOnSave() {
        assertEquals("Fix ", HelperWords.typedLabel("Fix "))
        assertEquals("Fix the build", HelperWords.typedLabel("Fix the build"))
        assertEquals("Fix", HelperWords.oneLineLabel("Fix "))
        assertEquals("a b", HelperWords.typedLabel("a\u0007 b"))
    }

    @Test fun followInChatSaysWhyItFailed() {
        assertEquals("That helper is gone.", HelperWords.followFailed(w, 404))
        assertEquals("HQ didn't answer in time.", HelperWords.followFailed(w, 0))
        assertEquals("HQ didn't answer in time.", HelperWords.followFailed(w, 503))
        assertEquals("Could not open the chat.", HelperWords.followFailed(w, 500))
        assertEquals("Could not open the chat.", HelperWords.followFailed(w, null))
    }

    private fun run(status: String, started: String = "2026-10-21T11:50:00+00:00", finished: String? = null, taskStatus: String? = null) =
        EdgeRun("ask-1", "thread-1", status, started, finished, "tk-1", "PERSONAL-INBOX-163", "Show the plant count", taskStatus)

    @Test fun aRunningEdgeWorkerIsAWorkingHelperOnThisPhone() {
        val c = HelperWords.edgeCard(w, run("pending"), now)
        assertEquals(HelperState.Working, c.state)
        assertEquals("Show the plant count", c.title)
        assertEquals("HQ", c.agent)
        assertEquals("this phone", c.where)
        assertEquals("Working on PERSONAL-INBOX-163", c.line)
        assertEquals("10 min", c.time)
        assertTrue(c.id.startsWith(HelperWords.EDGE_PREFIX))
    }

    @Test fun aFinishedRunSaysWhereItsTaskStands() {
        val done = HelperWords.edgeCard(w, run("answered", finished = "2026-10-21T10:00:00Z", taskStatus = "ready_for_review"), now)
        assertEquals(HelperState.Finished, done.state)
        assertEquals("PERSONAL-INBOX-163 · ready for your review", done.line)
        assertEquals("2 h ago", done.time)
        assertEquals(HelperState.Stopped, HelperWords.edgeCard(w, run("failed"), now).state)
    }

    @Test
    fun `a budget reads as dollars in every language`() {
        assertEquals("\$0.50", HelperWords.dollars(0.5))
    }

    @Test fun `a job names its repository as a word of its own, and its first line is the title`() {
        val task = HelperWords.githubTask("o/r", "  add a switch\nto settings  ")
        assertEquals("add a switch", task.getString("title"))
        assertTrue(task.getString("description").startsWith("Repository: o/r\n"))
        assertEquals("edge-task", task.getJSONArray("tags").getString(0))
    }

    @Test fun `the only allowed repository is chosen for you, a stale choice is not`() {
        assertEquals("o/r", HelperWords.chosenRepo(null, listOf("o/r")))
        assertEquals("o/r", HelperWords.chosenRepo("gone/x", listOf("o/r")))
        assertNull(HelperWords.chosenRepo(null, listOf("o/r", "o/s")))
        assertEquals("o/s", HelperWords.chosenRepo("o/s", listOf("o/r", "o/s")))
    }

    private val laptop = HqClient.HelperHost("laptop", reachable = true, error = null, agents = listOf("codex", "pi"))

    @Test fun `the start sheet offers HQ Coder and what the computer has`() {
        assertEquals(listOf(HelperWords.HQ_CODER, "codex", "pi"), HelperWords.startChoices(StartForm(host = "laptop", hosts = listOf(laptop))))
        assertEquals(listOf(HelperWords.HQ_CODER), HelperWords.startChoices(StartForm()))
    }

    @Test fun `a helper this computer lacks gives way to one it has`() {
        assertEquals("codex", HelperWords.fitHarness("codex", listOf("codex", "pi")))
        assertEquals("claude-code", HelperWords.fitHarness("pi", listOf("codex", "claude-code")))
        assertEquals("codex", HelperWords.fitHarness("claude-code", listOf("codex", "pi")))
        assertEquals(HelperWords.HQ_CODER, HelperWords.fitHarness("claude-code", emptyList()))
        assertEquals(HelperWords.HQ_CODER, HelperWords.fitHarness(HelperWords.HQ_CODER, listOf("codex")))
    }

    @Test fun `a helper starts from words or a task, on something the computer has`() {
        val form = StartForm(harness = "codex", host = "laptop", hosts = listOf(laptop))
        assertEquals(false, HelperWords.canStartHelper(form))
        assertEquals(true, HelperWords.canStartHelper(form.copy(job = "fix it")))
        assertEquals(true, HelperWords.canStartHelper(form.copy(task = Attached("T-1", "A task"))))
        assertEquals(false, HelperWords.canStartHelper(form.copy(job = "fix it", harness = "claude-code")))
    }

    @Test fun `HQ Coder needs GitHub connected and one repository`() {
        val repo = { name: String -> HqClient.GithubRepo(name, flagged = false, picked = true, secrets = emptyList(), previews = emptyList(), hasCi = true, protected = true) }
        val link = { repos: List<HqClient.GithubRepo> -> HqClient.GithubLink("connected", "owner", "selected", null, null, true, repos) }
        val form = StartForm(job = "fix it", harness = HelperWords.HQ_CODER)
        assertEquals(false, HelperWords.canStartCoder(form, null))
        assertEquals(true, HelperWords.canStartCoder(form, link(listOf(repo("o/a")))))
        assertEquals(false, HelperWords.canStartCoder(form, link(listOf(repo("o/a"), repo("o/b")))))
        assertEquals(true, HelperWords.canStartCoder(form.copy(repo = Attached("o/b", "o/b")), link(listOf(repo("o/a"), repo("o/b")))))
    }

    @Test fun `a typed repository is offered only when it reads as owner and name`() {
        assertEquals(listOf(Attached("o/a", "o/a")), HelperWords.repoChoices("a", listOf("o/a", "o/x")).take(1))
        assertEquals(listOf(Attached("me/new", "me/new")), HelperWords.repoChoices("me/new", listOf("o/a")))
        assertEquals(emptyList<Attached>(), HelperWords.repoChoices("not a repo", listOf("o/a")))
    }
    @Test fun aHelperStartedWithItsSandboxOffShowsABadgeWithTheTimeLeft() {
        val rows = example.hq.spike.data.helperRows(
            """{"sessions":[
                {"id":"h1","harness":"claude-code","status":"running","agent_status":"working","unsandboxed":{"level":"off","since":1000,"expires_at":12520}},
                {"id":"h2","harness":"claude-code","status":"running","agent_status":"working","unsandboxed":{"level":"none","since":1000,"expires_at":1030}},
                {"id":"h3","harness":"claude-code","status":"running","agent_status":"working","unsandboxed":{"level":"off","since":1000}},
                {"id":"h4","harness":"claude-code","status":"running","agent_status":"working"}]}""",
        )
        val now = 1000L
        assertEquals("UNSANDBOXED · 3 h 12 min left", HelperWords.unsandboxedBadge(w, rows[0].unsandboxed!!, now))
        assertEquals("NO WALLS AT ALL · 1 min left", HelperWords.unsandboxedBadge(w, rows[1].unsandboxed!!, now))
        assertNull("a record without an end is never an approval that lasts", rows[2].unsandboxed)
        assertNull(rows[3].unsandboxed)
        assertEquals(rows[0].unsandboxed, HelperWords.card(w, rows[0], null, now = LocalDateTime.of(2026, 10, 21, 12, 0, 0)).unsandboxed)
        assertNull(HelperWords.card(w, rows[3], null, now = LocalDateTime.of(2026, 10, 21, 12, 0, 0)).unsandboxed)
    }
}
