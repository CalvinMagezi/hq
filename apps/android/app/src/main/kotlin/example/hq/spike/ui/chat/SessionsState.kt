package example.hq.spike.ui.chat

import example.hq.spike.data.TeamInfo
import example.hq.spike.data.WatchedSession

/** The agents the open chat watches, for the header button and the sessions sheet. */
data class SessionsUi(
    /** The helper whose details are showing, or null. */
    val openId: String? = null,
    val sessions: List<WatchedSession> = emptyList(),
    /** Sessions with a stop request in flight; their rows ignore taps. */
    val busy: Set<String> = emptySet(),
    /** What is left of each lane's allowance, for the ring round a helper; null until read, or when reading is off. */
    val lanes: example.hq.spike.data.LaneReport? = null,
    /** The teams of helpers, working ones first; empty until read, and when there is none. */
    val teams: List<TeamInfo> = emptyList(),
    /** The team whose sheet is showing, or null. */
    val openTeamId: String? = null,
    /** Teams with a stop in flight; their button ignores taps. */
    val stoppingTeams: Set<String> = emptySet(),
) {
    /**
     * The agents that run now. The chat keeps every session it ever watched, so the header number, the sheet and the Helpers pane
     * count and list only these: an agent that ended is history, not something HQ is looking after.
     */
    val live: List<WatchedSession> get() = sessions.filter { it.running }
    val count: Int get() = live.size
    val waiting: Int get() = live.count { it.needsAnswer }

    /** The helper whose details are showing; null when none is open or it has since ended. */
    val opened: WatchedSession? get() = live.firstOrNull { it.id == openId }
    val open: Boolean get() = opened != null

    /** The teams with a helper at work: the ones that get a circle. A settled team is History; its roll-up reaches the owner as a card. */
    val workingTeams: List<TeamInfo> get() = teams.filter { it.state == "working" }

    /** The team whose sheet is showing; null when none is open or it has since gone from the list. */
    val openedTeam: TeamInfo? get() = teams.firstOrNull { it.id == openTeamId }
}

/** The rules for [SessionsUi], pure so the optimistic switch and its rollback are tested without a phone. */
object SessionsReducer {
    /** A refresh replaces the list. A helper that is gone takes its busy mark, and its open details, with it. */
    fun loaded(ui: SessionsUi, fresh: List<WatchedSession>): SessionsUi =
        ui.copy(sessions = fresh, busy = ui.busy.filter { id -> fresh.any { it.id == id } }.toSet(), openId = ui.openId?.takeIf { id -> fresh.any { it.id == id && it.running } })

    fun stopRequested(ui: SessionsUi, id: String): SessionsUi =
        if (id in ui.busy || ui.sessions.none { it.id == id }) ui else ui.copy(busy = ui.busy + id)

    fun stopped(ui: SessionsUi, id: String): SessionsUi =
        ui.copy(sessions = ui.sessions.filterNot { it.id == id }, busy = ui.busy - id, openId = ui.openId?.takeIf { it != id })

    fun stopFailed(ui: SessionsUi, id: String): SessionsUi = ui.copy(busy = ui.busy - id)

    /** A refresh replaces the teams. A team that is gone closes its sheet and drops its stop mark. */
    fun teamsLoaded(ui: SessionsUi, fresh: List<TeamInfo>): SessionsUi =
        ui.copy(teams = fresh, openTeamId = ui.openTeamId?.takeIf { id -> fresh.any { it.id == id } }, stoppingTeams = ui.stoppingTeams.filter { id -> fresh.any { it.id == id } }.toSet())

    fun teamOpened(ui: SessionsUi, id: String): SessionsUi = if (ui.teams.any { it.id == id }) ui.copy(openTeamId = id) else ui

    fun teamClosed(ui: SessionsUi): SessionsUi = ui.copy(openTeamId = null)

    fun teamStopRequested(ui: SessionsUi, id: String): SessionsUi =
        if (id in ui.stoppingTeams || ui.teams.none { it.id == id }) ui else ui.copy(stoppingTeams = ui.stoppingTeams + id)

    fun teamStopDone(ui: SessionsUi, id: String): SessionsUi = ui.copy(stoppingTeams = ui.stoppingTeams - id)

    /** The name a row and its screen reader label use: the label, else the harness, else a plain word. */
    fun name(s: WatchedSession, fallback: String): String = s.label.ifBlank { s.harness }.ifBlank { fallback }
}
