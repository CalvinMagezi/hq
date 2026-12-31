package example.hq.spike.ui.inbox

import example.hq.spike.data.HqClient.InboxItem
import java.time.Instant
import java.time.ZoneOffset
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class InboxWordsTest {
    private fun item(title: String, description: String, actions: List<String> = listOf("approve", "reject"), source: String? = null, kind: String = "action_needed") =
        InboxItem("val_1", kind, title, description, "pending", "2026-10-21T12:00:00+00:00", null, source, null, actions)

    private val blocked = """
        Session s-42 on mac-mini is blocked on a prompt or approval:
        ----- session output -----
        Do you want to edit Chat.dc.html?
        ❯ 1. Yes
          2. No
        ----- end session output -----
        Read it with `harness_session_logs`, answer with `harness_session_send`.
    """.trimIndent()

    @Test fun aLaterOffersRowShowsTheServersWordForBringingItBack() {
        val later = InboxItem("val_9", "fyi", "Still want to add this to your tasks?", "Open this to bring it back to your chat.", "pending", "2026-10-21T12:00:00+00:00", null, "scheduled-offer", null, listOf("open", "dismiss"), openLabel = "Bring it back")
        assertEquals("Bring it back", InboxWords.card(later).openLabel)
        assertEquals("Take it up again", InboxWords.card(later.copy(openLabel = "Take it up again")).openLabel)
        // An HQ that sends no word still gets the button; the screen falls back to "Bring it back".
        assertEquals("", InboxWords.card(later.copy(openLabel = null)).openLabel)
    }

    @Test fun everyOtherRowHasNoBringItBackButton() {
        val plain = item("Backup finished", "All good.", actions = listOf("dismiss", "acknowledge"), kind = "fyi")
        assertNull(InboxWords.card(plain).openLabel)
        assertNull(InboxWords.card(item("HQ wants to run bash", "x")).openLabel)
        val answered = InboxItem("val_9", "fyi", "t", "d", "dismissed", "2026-10-21T12:00:00+00:00", null, "scheduled-offer", null, emptyList(), openLabel = "Bring it back")
        assertNull(InboxWords.card(answered).openLabel)
    }

    @Test fun anItemThatHandsOverAFileKeepsItsPathAndShowsOnlyItsName() {
        val plain = item("Weekly sheet is ready", "Totals inside.", actions = listOf("dismiss"), source = "agent_notify", kind = "fyi")
        assertNull(InboxWords.card(plain).file)
        assertNull(InboxWords.card(plain).fileName)
        val withFile = InboxWords.card(plain.copy(file = "Exports/2026-12/week.xlsx"))
        assertEquals("Exports/2026-12/week.xlsx", withFile.file)
        assertEquals("week.xlsx", withFile.fileName)
        assertNull(InboxWords.card(plain.copy(file = "Exports/")).fileName)
    }

    @Test fun aHelperAtAPromptBecomesOneOkAndNamesTheSession() {
        val c = InboxWords.card(item("Harness session 'claude in hq-oss' is waiting for you", blocked, source = "session-supervisor"))
        assertEquals(CardKind.HelperAsks, c.kind)
        assertEquals("Claude needs your OK", c.title)
        assertEquals("s-42", c.sessionId)
        assertEquals("mac-mini", c.where)
        assertTrue(c.canAllow)
        assertEquals("Allow once", c.allowLabel)
        assertEquals("Wants to edit one file: Chat.dc.html", c.body)
        assertEquals(listOf("Do you want to edit Chat.dc.html?", "❯ 1. Yes", "  2. No"), c.excerpt)
    }

    /** Exactly what the session supervisor posts for a GitHub Copilot CLI dialog, screen lines as captured from Copilot 1.0.105. */
    private fun copilotNotice(vararg dialog: String) = listOf(
        "Session hs-github-copilot-1 on laptop is blocked on a prompt or approval:",
        "----- session output -----",
        "╭──────────────────────────────────────────────╮",
        *dialog.map { "│ $it" }.toTypedArray(),
        "│ ↑/↓ to navigate · enter to select · esc to cancel",
        "╰──────────────────────────────────────────────╯",
        "----- end session output -----",
        "Read it with `harness_session_logs`, answer with `harness_session_send` (text, or `keys` such as down and enter).",
    ).joinToString("\n")

    @Test fun aCopilotCommandDialogCanBeAllowedOnceFromTheCard() {
        val notice = copilotNotice(
            "Create sub/a.txt", "╭────────╮", "│ mkdir -p sub && touch sub/a.txt │", "╰────────╯", "",
            "Do you want to run this command?", "", "❯ 1. Yes", "  2. Yes, and don't ask again for `mkdir` and `touch` in this directory", "  3. No, and tell Copilot what to do differently (Esc to stop)", "",
        )
        val c = InboxWords.card(item("Harness session 'copilot-check' is waiting for you", notice, source = "session-supervisor"))
        assertEquals(CardKind.HelperAsks, c.kind)
        assertEquals("hs-github-copilot-1", c.sessionId)
        assertTrue(c.canAllow)
        assertEquals("Allow once", c.allowLabel)
        assertTrue(c.body, c.body.contains("mkdir -p sub"))
    }

    /** Copilot's path dialog highlights "remember this path": Enter would widen what the session may do, so the card does not offer it. */
    @Test fun aDialogWhoseHighlightedChoiceIsNotYesOnceIsNotAllowedFromTheCard() {
        val notice = copilotNotice(
            "Allow path access", "This action may read or write the following path outside the paths currently allowed for this session.",
            "/tmp -> /private/tmp", "", "Do you want to allow this?", "", "  1. Yes", "❯ 2. Yes, and remember this path for this session", "  3. No (Esc)", "",
        )
        val c = InboxWords.card(item("Harness session 'copilot-check' is waiting for you", notice, source = "session-supervisor"))
        assertEquals(CardKind.HelperAsks, c.kind)
        assertFalse(c.canAllow)
        assertEquals("Open helper", c.allowLabel)
    }

    private fun bashNotice(vararg command: String) = "Session s-7 on mac-mini is blocked on a prompt or approval:\n----- session output -----\n" +
        (listOf("Bash command") + command + listOf("Do you want to proceed?", "❯ 1. Yes", "  2. No")).joinToString("\n") + "\n----- end session output -----\nRead it with x"

    @Test fun aShortCommandIsShownOnTheCardAndCanBeAnsweredThere() {
        val c = InboxWords.card(item("Helper 'claude in x' is waiting for you", bashNotice("ls -la"), source = "session-supervisor"))
        assertTrue(c.canAllow)
        assertEquals("Allow once", c.allowLabel)
        assertTrue(c.body.contains("ls -la"))
    }

    @Test fun aLongCommandOrAPlanIsNotAnsweredFromTheCardOrTheShade() {
        val long = InboxWords.card(item("Helper 'claude in x' is waiting for you", bashNotice("rm -rf build", "--flag-one --flag-two", "--flag-three --flag-four", "> /tmp/out.log"), source = "session-supervisor"))
        assertFalse(long.canAllow)
        assertEquals("Open helper", long.allowLabel)
        assertEquals("s-7", long.sessionId)
        val plan = "Session s-8 on mac is blocked on a prompt or approval:\n----- session output -----\nWould you like to proceed?\n❯ 1. Yes, and auto-accept edits\n  2. No\n----- end session output -----"
        val p = InboxWords.card(item("Helper 'claude in x' is waiting for you", plan, source = "session-supervisor"))
        assertFalse(p.canAllow)
        assertEquals("Open helper", p.allowLabel)
    }

    @Test fun aNoticeThatQuotesNoQuestionCannotBeAnsweredFromTheCard() {
        val c = InboxWords.card(item("Helper 'claude in x' is waiting for you", "Session s-9 on mac is blocked on a prompt or approval:\nRead it with x", source = "session-supervisor"))
        assertFalse(c.canAllow)
        assertEquals("Open helper", c.allowLabel)
        assertEquals(emptyList<String>(), c.excerpt)
    }

    @Test fun aHelperWithNoSessionInTheTextCannotBeAllowedFromHere() {
        val c = InboxWords.card(item("Harness session 'codex' is waiting for you", "Something went wrong"))
        assertFalse(c.canAllow)
    }

    @Test fun aChatHelperThatNeedsAnAnswerIsLookedAt() {
        val c = InboxWords.card(item("Harness session 'codex' needs an answer", "Session s-7 on mac-mini is waiting at a prompt. Its chat has the details.", source = "session_chat"))
        assertEquals(CardKind.HelperStuck, c.kind)
        assertFalse(c.canAllow)
        assertEquals("Take a look", c.allowLabel)
    }

    @Test fun anHqThatSendsItsReadFirstRuleDecidesWhetherAllowShowsOnTheCard() {
        val facts = example.hq.spike.data.HqClient.ApprovalFacts("web_fetch", "{}", loses = false, verb = null, tainted = true, ruled = true)
        val title = "HQ wants to open a web page"
        // No reason from HQ: Allow is on the card, however long the words are and even when the chat is tainted.
        val open = InboxWords.card(item(title, "x".repeat(900)).copy(approval = facts))
        assertTrue(open.canAllow)
        assertNull(open.readFirst)
        // A reason from HQ: the card says why and leaves Allow to the details page.
        val outside = InboxWords.card(item(title, "short").copy(approval = facts.copy(readFirst = "outside_text")))
        assertFalse(outside.canAllow)
        assertEquals("outside_text", outside.readFirst)
        assertEquals("long_request", InboxWords.card(item(title, "short").copy(approval = facts.copy(readFirst = "long_request"))).readFirst)
    }

    @Test fun anApprovalShowsHqsWordsWithTheJsonTakenOutWhenItSendsThem() {
        val facts = example.hq.spike.data.HqClient.ApprovalFacts("web_fetch", "{}", loses = false, verb = null, tainted = false, words = "Open https://a.example")
        val c = InboxWords.card(item("HQ wants to open a web page", "Your chat with HQ asks to run web_fetch {\"url\": \"https://a.example\"}").copy(approval = facts))
        assertEquals("Open https://a.example", c.fullBody)
    }

    @Test fun anApprovalKeepsItsOwnWordsAndAllowsOnlyWhenShort() {
        val untainted = example.hq.spike.data.HqClient.ApprovalFacts("bash", "{}", loses = false, verb = null, tainted = false)
        assertTrue(InboxWords.card(item("Delete 3 old backups?", "The nightly backup wants to remove the 3 oldest copies.", source = "backup-task").copy(approval = untainted)).canAllow)
        // Without a summary or taint info, details must be opened first even when short.
        assertFalse(InboxWords.card(item("Delete 3 old backups?", "The nightly backup wants to remove the 3 oldest copies.", source = "backup-task")).canAllow)
        val long = InboxWords.card(item("Run this?", "x".repeat(500)).copy(approval = untainted))
        assertFalse(long.canAllow)
        assertTrue(long.body.length <= 401)
    }

    @Test fun aLongApprovalIsReadInFullOnItsOwnPageAndStaysAnswerableThere() {
        val words = (1..120).joinToString(" ") { "word$it" }
        val c = InboxWords.card(item("Run this?", words))
        assertEquals(CardKind.Approval, c.kind)
        assertFalse("the card is too short to approve from", c.canAllow)
        assertTrue(c.body.endsWith("…"))
        assertEquals("the page shows all of it", words, c.fullBody)
    }

    @Test fun anApprovalOfExactlyTheCapIsNotCutAndCanBeAnsweredFromTheCard() {
        val untainted = example.hq.spike.data.HqClient.ApprovalFacts("bash", "{}", loses = false, verb = null, tainted = false)
        val exact = InboxWords.card(item("Run this?", "y".repeat(400)).copy(approval = untainted))
        assertTrue(exact.canAllow)
        assertEquals("y".repeat(400), exact.body)
        assertFalse(InboxWords.card(item("Run this?", "y".repeat(401)).copy(approval = untainted)).canAllow)
    }

    @Test fun anUpdateHasNoAnswerAndAFittingIcon() {
        val c = InboxWords.card(item("Backup finished", "2,860 notes saved.", actions = listOf("dismiss"), kind = "value_item"))
        assertEquals(CardKind.Update, c.kind)
        assertEquals(CardIcon.Check, c.icon)
        assertEquals(CardIcon.Warning, InboxWords.card(item("Disk space is getting low", "", listOf("dismiss"), kind = "value_item")).icon)
    }

    @Test fun agesAndTimesAreReadFromHqsOffsetForm() {
        val now = Instant.parse("2026-10-21T12:05:00Z")
        assertEquals("5 min ago", InboxWords.ago("2026-10-21T12:00:00+00:00", now))
        assertEquals("1 hour ago", InboxWords.ago("2026-10-21T11:00:00+00:00", now))
        assertEquals("yesterday", InboxWords.ago("2026-10-20T10:00:00+00:00", now))
        assertEquals("14:02", InboxWords.clock("2026-10-21T14:02:11.5+00:00", ZoneOffset.UTC))
        assertEquals("", InboxWords.ago("junk", now))
    }

    @Test fun theQuestionIsPickedNotTheChoicesUnderIt() {
        assertEquals("Do you want to edit Chat.dc.html?", InboxWords.lastLine(blocked))
        assertEquals("Proceed", InboxWords.lastLine("Session s on h is blocked on a prompt or approval:\nProceed\nRead it with x"))
        // A screen with no question in it: the line that closes the quote is never the question.
        assertEquals("Running the tests now", InboxWords.lastLine("Session s on h is blocked on a prompt or approval:\n----- session output -----\nRunning the tests now\n----- end session output -----\nRead it with x"))
        assertEquals("", InboxWords.lastLine("Session s on h is blocked on a prompt or approval:\n----- session output -----\n----- end session output -----\nRead it with x"))
    }

    @Test fun aTaskReadyToCheckIsNotOfferedAsAllow() {
        val c = InboxWords.card(item("FR-58: Voice entry: skeleton and first test", "Add **a service** so it can be chosen. See `hq net`.", source = "task_ready_for_review"))
        assertEquals(CardKind.TaskReview, c.kind)
        assertEquals("Voice entry: skeleton and first test", c.title)
        assertEquals("FR-58", c.taskRef)
        assertEquals("Check it", c.allowLabel)
        assertFalse(c.canAllow)
        assertEquals("Add a service so it can be chosen. See hq net.", c.body)
        assertEquals("Task ready to check", c.where)
    }

    @Test fun taskReviewsSitBetweenHelperQuestionsAndOtherApprovals() {
        val pending = listOf(
            item("Delete 3 old backups?", "The nightly backup wants to remove them.", source = "backup"),
            item("FR-1: Check me", "done", source = "task_ready_for_review"),
            item("Helper 'claude in x' is waiting for you", blocked, source = "session-supervisor"),
            item("Backup finished", "ok", actions = emptyList(), kind = "fyi"),
        )
        val lists = inboxLists(pending, emptyList())
        assertEquals(listOf(CardKind.HelperAsks, CardKind.TaskReview, CardKind.Approval), lists.needs.map { it.kind })
        assertEquals(1, lists.updates.size)
    }

    @Test fun anUpdateShowsNoBackticksOrStars() {
        val c = InboxWords.card(item("Skills improved: x", "Undo any change with `hq skills revert <name>`. **Done.**", actions = emptyList(), kind = "fyi"))
        assertEquals("Undo any change with hq skills revert <name>. Done.", c.body)
    }

    @Test fun aDayIsNamedTodayYesterdayOrByDate() {
        val now = Instant.parse("2026-10-21T12:00:00Z")
        val utc = ZoneOffset.UTC
        assertEquals("Today", InboxWords.dayLabel("2026-10-21T01:00:00+00:00", now, utc))
        assertEquals("Yesterday", InboxWords.dayLabel("2026-10-20T23:00:00+00:00", now, utc))
        assertEquals(java.time.LocalDate.of(2026, 10, 17).format(java.time.format.DateTimeFormatter.ofPattern("EEE d MMM", java.util.Locale.getDefault())), InboxWords.dayLabel("2026-10-17T10:00:00+00:00", now, utc))
        assertEquals("Earlier", InboxWords.dayLabel("not a date", now, utc))
    }

    @Test fun whatTheOwnerDecidedIsListedWithTheTaskTitleOnly() {
        val history = listOf(
            // The server sends no actions for an item that is no longer pending.
            InboxItem("h1", "action_needed", "FR-278: Phase 5: game layer", "", "dismissed", "2026-10-21T12:00:00+00:00", null, "task_ready_for_review", null, emptyList()),
        )
        assertEquals("Not now: Phase 5: game layer", inboxLists(emptyList(), history).done.single().title)
    }

    @Test fun aRequestTheOwnerSaidNoToWasDeclinedAndATaskWasOnlyPutOff() {
        assertEquals("Declined: ", InboxWords.decidedWord(CardKind.Approval, approved = false))
        assertEquals("Declined: ", InboxWords.decidedWord(CardKind.HelperAsks, approved = false))
        assertEquals("Not now: ", InboxWords.decidedWord(CardKind.TaskReview, approved = false))
        assertEquals("Allowed: ", InboxWords.decidedWord(CardKind.Approval, approved = true))
    }

    private fun dialog(approve: String?, answered: Boolean = false) =
        example.hq.spike.data.HqClient.AlertDialog("hs-9", 7, "path", "Do you want to allow this?", "/tmp -> /private/tmp", approve, answered)

    @Test fun aDialogTheServerReadIsAnsweredThroughItNotByKeys() {
        val c = InboxWords.card(item("Helper 'copilot' is waiting for you", blocked, source = "session-supervisor").copy(dialog = dialog("Yes")))
        assertEquals(CardKind.HelperAsks, c.kind)
        assertEquals("Copilot needs your OK", c.title)
        assertEquals("Do you want to allow this?\n/tmp -> /private/tmp", c.body)
        assertEquals("hs-9", c.sessionId)
        assertTrue(c.canAllow)
        assertEquals("Allow once", c.allowLabel)
        assertEquals(dialog("Yes"), c.dialog)
    }

    @Test fun aDialogWithNoYesOnceAnswerOffersNoAllow() {
        val c = InboxWords.card(item("Helper 'copilot' is waiting for you", blocked, source = "session-supervisor").copy(dialog = dialog(null)))
        assertFalse(c.canAllow)
        assertEquals("Open helper", c.allowLabel)
        assertEquals(dialog(null), c.dialog)
    }

    @Test fun anAnsweredDialogFallsBackToTheQuotedScreen() {
        val c = InboxWords.card(item("Harness session 'claude in hq-oss' is waiting for you", blocked, source = "session-supervisor").copy(dialog = dialog("Yes", answered = true)))
        assertEquals(null, c.dialog)
        assertEquals("s-42", c.sessionId)
    }

    @Test fun aNewSignInIsItsOwnCardAndNeverAnApprovalToAllow() {
        val signIn = item("A new sign-in to your HQ", "Signed in with a code signed in with a one-time code at 2026-11-06 14:08 UTC.", source = "device_sign_in").copy(signInDevice = "dev-7")
        val c = InboxWords.card(signIn)
        assertEquals(CardKind.SignIn, c.kind)
        assertEquals("dev-7", c.signInDevice)
        assertFalse(c.canAllow)
        // The server's own description is not shown: the card composes its line from the catalogue.
        assertEquals("", c.body)
        val lists = inboxLists(listOf(item("Delete 3 old backups?", "Remove them."), signIn), emptyList())
        assertEquals(CardKind.SignIn, lists.needs.first().kind)
    }

    @Test fun aStoppedHelperIsAnsweredWithItsOwnWordsNeverAllowOrNotNow() {
        val desk = InboxWords.card(item("Codex reached its spending cap", "Codex has spent $5.00 of its $5.00 cap.", listOf("raise_cap", "stop_desk", "approve", "reject"), "desk-cap"))
        assertEquals(CardKind.DeskCap, desk.kind)
        assertFalse("no Allow from a notice, the lock screen or a batch", desk.canAllow)
        val paused = InboxWords.card(item("Codex is paused", "It used its job allowance.", listOf("resume_helper", "stop_helper", "approve", "reject"), "job-envelope"))
        assertEquals(CardKind.PausedHelper, paused.kind)
        assertFalse(paused.canAllow)
        assertEquals("raise_cap", InboxWords.actionFor(desk.kind, true))
        assertEquals("stop_desk", InboxWords.actionFor(desk.kind, false))
        assertEquals("resume_helper", InboxWords.actionFor(paused.kind, true))
        assertEquals("stop_helper", InboxWords.actionFor(paused.kind, false))
        assertEquals("reject", InboxWords.actionFor(CardKind.Approval, false))
    }

    @Test fun onlyNewNotesThatReadNothingOutsideAreFiledTogether() {
        val needs = listOf("val_1", "val_2", "val_3", "val_4").map { InboxWords.card(item("Notes", "Filed", source = HandoffDesk.SOURCE).copy(id = it)) }
        fun staged(id: String, kind: String = "note", tainted: Boolean = false, replaces: Boolean = false) = example.hq.spike.data.StagedHandoff(id, kind, tainted, replaces)
        val safe = HandoffDesk.safeCount(
            listOf(staged("val_1"), staged("val_2", tainted = true), staged("val_3", replaces = true), staged("val_4", kind = "email"), staged("val_9")),
            needs,
        )
        assertEquals(1, safe)
    }
}
