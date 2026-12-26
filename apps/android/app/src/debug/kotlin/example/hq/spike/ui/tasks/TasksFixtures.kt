package example.hq.spike.ui.tasks

import example.hq.spike.data.HqClient.TaskItem
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.ZoneOffset

/** Fixed Tasks screens for checking against the design with no hq: `--es fixture t-today`, `t-upcoming`, `t-all`, `t-quick`, `t-ready`. */
fun tasksFixture(name: String?): TasksUi? {
    val today = LocalDate.now()
    val hoursAgo = LocalDateTime.now(ZoneOffset.UTC).minusHours(3).toString().replace('T', ' ').substringBefore('.')
    fun t(id: String, title: String, status: String = "to_do", priority: String? = null, due: LocalDate? = null, start: LocalDate? = null, reason: String? = null, steps: Pair<Int, Int> = 0 to 0, ready: String? = null, desc: String = "") =
        TaskItem(id, "T-$id", title, desc, status, priority, due?.toString(), start?.toString(), emptyList(), emptyList(), null, steps.second, steps.first, reason, ready, "2026-10-0${id.takeLast(1).ifEmpty { "1" }} 10:00:00")
    val tasks = listOf(
        t("1", "Soak, reboot test, cleanup of old copies", "blocked", reason = "needs a reboot window"),
        t("2", "Nightly off-device backup", "ready_for_review", ready = hoursAgo, desc = "Set up a nightly encrypted copy of the vault to the Mac. First run wrote one archive and verified 2,860 notes."),
        t("3", "Workstream A: first run for a phone-only user", "in_progress", steps = 1 to 3),
        t("4", "Workstream C: a native view instead of the WebView", "in_progress", priority = "high", due = today.plusDays(3)),
        t("5", "Check Samsung battery whitelist", priority = "high", start = today.plusDays(1)),
        t("6", "Release build and certificate renewal", due = today.plusDays(2)),
        t("7", "Shrink or retire the hub droplet", due = today.plusDays(2)),
        t("8", "Plan the winter soak test", due = today.plusDays(30)),
        t("9", "Tidy the vault folders"),
    )
    val stuckSince = LocalDateTime.now(ZoneOffset.UTC).minusDays(2).toString().replace('T', ' ').substringBefore('.')
    val withDetail = tasks.map { if (it.id == "1") it.copy(blockedSince = stuckSince, waitingOn = "you", priority = null) else it }
    val finished = listOf(t("d1", "Plan the cutover week", "complete").copy(completedAt = hoursAgo), t("d2", "Pick the soak test phone", "complete").copy(completedAt = hoursAgo))
    val put = listOf(t("x1", "Old idea: a desktop widget", "to_do").copy(archivedAt = hoursAgo))
    val helpers = listOf(example.hq.spike.data.HqClient.WorkSession("4", "hq", "claude-code", "/work/hq-oss"))
    val base = TasksUi(loaded = true, tasks = withDetail + finished, today = today, archived = put, sessions = helpers)
    val real = TasksUi(loaded = true, tasks = realTasks(today), today = today)
    return when (name) {
        "t-real" -> real
        "t-real-open" -> real.copy(expanded = setOf("waiting"))
        "t-real-all" -> real.copy(tab = TaskTab.All)
        "t-today" -> base
        "t-upcoming" -> base.copy(tab = TaskTab.Upcoming)
        "t-all" -> base.copy(tab = TaskTab.All)
        "t-select" -> base.copy(tab = TaskTab.All, selected = setOf("3", "4"))
        "t-select-status" -> base.copy(tab = TaskTab.All, selected = setOf("3", "4"), bulkPrompt = "status")
        "t-all-stuck" -> base.copy(tab = TaskTab.All, chip = AllChip.Stuck)
        "t-all-done" -> base.copy(tab = TaskTab.All, chip = AllChip.Done)
        "t-all-archived" -> base.copy(tab = TaskTab.All, chip = AllChip.Archived)
        "t-archived" -> base.copy(tab = TaskTab.All, chip = AllChip.Archived, detail = TaskDetail(put[0].copy(description = "Not needed now."), loading = false))
        "t-quick" -> base.copy(quick = QuickState("Check Samsung battery whitelist tomorrow !high #inbox"))
        "t-more" -> base.copy(quick = QuickState("Check Samsung battery whitelist", more = true, priority = "high", due = today.plusDays(1)))
        "t-ready" -> base.copy(detail = TaskDetail(tasks[1], loading = false))
        "t-detail" -> base.copy(detail = TaskDetail(tasks[3].copy(description = "A native view for the whole app."), subtasks = listOf(t("a", "Map the current mobile UI", "complete"), t("b", "Draft the Compose design"), t("c", "Spike chat for T5")), loading = false))
        "t-links" -> base.copy(detail = TaskDetail(tasks[3].copy(description = "STATE: deployed and verified at https://dev.example.com/app (signed in as admin). Docs: https://example.com/docs/setup.\nSession: https://example.com/code/session_01AB, then check (https://example.com/a)."), subtasks = emptyList(), loading = false))
        else -> null
    }
}

/** The shapes the live list has: dozens of tasks waiting to be checked with long titles, and to-dos that only start today. */
private fun realTasks(today: LocalDate): List<TaskItem> {
    val days = listOf(9L, 8L, 6L, 5L, 3L, 3L, 2L, 2L, 1L, 1L)
    val subjects = listOf(
        "Garden: the north beds flood after heavy rain (check the drain, the slope and the gutter outlet)",
        "Bakery orders: the Saturday list has been wrong since last week (two late changes were missed, 14 loaves short); the old sheet is still on the wall",
        "Stage 0: write the opening checklist for the shop (keys, lights, float, cold room temperature)",
        "Quick win: shorten the delivery slip so long names fit, and check the printed route cards",
        "Seed catalogue lets a helper reorder the whole list when only one shelf is theirs",
        "Decide which recipes go on the autumn menu (all 93 are still marked as ideas)",
    )
    val ready = (1..74).map { i ->
        val ago = LocalDateTime.now(ZoneOffset.UTC).minusDays(days[i % days.size]).toString().replace('T', ' ').substringBefore('.')
        TaskItem("r$i", "FR-$i", subjects[i % subjects.size] + if (i > subjects.size) " (part $i)" else "", "", "ready_for_review", null, null, null, emptyList(), emptyList(), null, 0, 0, null, ago, "2026-10-1${i % 10} 10:00:00")
    }
    fun open(id: String, title: String, status: String, priority: String? = null, start: LocalDate? = null, due: LocalDate? = null, steps: Pair<Int, Int> = 0 to 0) =
        TaskItem(id, "FR-$id", title, "", status, priority, due?.toString(), start?.toString(), emptyList(), emptyList(), null, steps.second, steps.first, null, null, "2026-10-0${id.takeLast(1)} 10:00:00")
    return ready + listOf(
        open("901", "Stage 0: merge the two price lists, copy over the discount rules, check the totals, add the allergen notes and print the new board", "in_progress", "urgent"),
        open("902", "Service the bread oven: door seal, thermostat calibration, steam valve, spare fuse", "in_progress", "high"),
        open("903", "Move the order book from paper to the shared sheet, same columns, no new rules", "to_do", "high", start = today),
        open("904", "Time how long the morning deliveries take now", "to_do", "high", start = today.minusDays(1)),
        open("905", "Move the stall from the old market pitch to the new one by the bus park", "to_do", "urgent", due = today.minusDays(7), steps = 2 to 12),
        open("906", "Paperwork pack for the first school order (invoice, allergen sheet, delivery log, contacts)", "to_do", "high", start = today.minusDays(20), due = today.plusDays(46), steps = 4 to 11),
    )
}
