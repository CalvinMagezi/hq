package online.agenthq.home

internal data class AgentPanelRow(val state: AgentState, val name: String?, val taskTitle: String?)

internal data class AgentCounts(val working: Int, val idle: Int, val waiting: Int)

internal sealed interface TodayRows {
    object Unreachable : TodayRows

    data class Panels(
        val approvals: Int,
        val newestApprovalTitle: String?,
        val agentCounts: AgentCounts,
        val agents: List<AgentPanelRow>,
        val runningTasks: Int,
        val activeTaskTitle: String?,
        val digest: DigestPanelRows?,
    ) : TodayRows
}

internal fun todayRows(state: HqState?, digest: DigestState, locked: Boolean, now: Long, held: Boolean = false): TodayRows {
    if (state == null || (!held && state.isStale(now))) return TodayRows.Unreachable
    val counts = state.agents.groupingBy(HqAgent::state).eachCount()
    return TodayRows.Panels(
        approvals = state.approvals,
        newestApprovalTitle = state.newestApprovalTitle.takeUnless { locked },
        agentCounts = AgentCounts(
            counts.getOrDefault(AgentState.WORKING, 0),
            counts.getOrDefault(AgentState.IDLE, 0),
            counts.getOrDefault(AgentState.WAITING, 0),
        ),
        agents = if (locked) emptyList() else state.agents.map { AgentPanelRow(it.state, it.name, it.taskTitle) },
        runningTasks = state.tasksRunning,
        activeTaskTitle = state.activeTaskTitle.takeUnless { locked },
        digest = digestPanelRows(digest, locked),
    )
}

internal sealed interface DigestPanelRows {
    data class Total(val count: Int) : DigestPanelRows
    data class Counts(val perApp: List<AppCount>) : DigestPanelRows
    data class Groups(val groups: List<DigestGroup>) : DigestPanelRows
}

internal fun digestPanelRows(state: DigestState, locked: Boolean): DigestPanelRows? = when (state) {
    DigestState.Unavailable -> null
    is DigestState.Counts -> if (locked) DigestPanelRows.Total(state.perApp.sumOf(AppCount::count))
        else DigestPanelRows.Counts(state.perApp)
    is DigestState.Rows -> if (locked) DigestPanelRows.Total(state.groups.sumOf { it.titles.size })
        else DigestPanelRows.Groups(state.groups)
}
