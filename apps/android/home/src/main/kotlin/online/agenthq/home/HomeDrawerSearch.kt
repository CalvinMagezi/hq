package online.agenthq.home

import android.content.Context
import android.content.Intent
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.ScrollableDefaults
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.grid.LazyGridScope
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberOverscrollEffect
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.sp
import androidx.core.net.toUri

internal enum class DrawerOpening { BROWSE, SEARCH }

private val SearchTextSize = 16.sp
private val SearchDetailSize = 12.sp
private const val HQ_CAPTURE = "example.hq.spike.capture.CaptureActivity"

/** Opens search. With HQ installed, its mark on the right goes straight to typing to HQ. */
@Composable
internal fun HomeSearchPill(openSearch: () -> Unit, hqApp: LaunchableApp?, launch: (LaunchableApp) -> Unit) {
    val context = LocalContext.current
    Row(
        Modifier.fillMaxWidth().padding(top = Tokens.Gap, bottom = Tokens.Gap).heightIn(min = Tokens.TouchTarget)
            .clip(CircleShape).background(Tokens.Panel),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            Modifier.weight(1f).heightIn(min = Tokens.TouchTarget).clip(CircleShape)
                .clickable(role = Role.Button, onClick = openSearch).padding(horizontal = Tokens.Inset),
            contentAlignment = Alignment.CenterStart,
        ) {
            BasicText(
                stringResource(if (hqApp != null) R.string.home_ask_or_search else R.string.home_search),
                style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Ink, fontSize = SearchTextSize),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        val mark = hqApp?.let { rememberAppIcon(it) }
        if (hqApp != null && mark != null) {
            Box(
                Modifier.size(Tokens.TouchTarget).clip(CircleShape).clickable(role = Role.Button) {
                    if (!context.openHqLink("hq://chat?compose=1")) launch(hqApp)
                },
                contentAlignment = Alignment.Center,
            ) {
                Image(mark, stringResource(R.string.ask_hq), Modifier.size(Tokens.DockIcon))
            }
        }
    }
}

@Composable
internal fun AppDrawer(
    apps: List<LaunchableApp>,
    arrangement: HomeArrangement,
    state: HqState?,
    locked: Boolean,
    opening: DrawerOpening,
    style: HomeStyle,
    reduceMotion: Boolean,
    used: List<String>,
    close: () -> Unit,
    launch: (LaunchableApp) -> Unit,
    /** The whole app list is still being read, and [apps] holds at most the dock's. */
    loading: Boolean = false,
) {
    val field = remember { TextFieldState() }
    val query = field.text.toString()
    val useOrder = remember(used) { used.withIndex().associate { it.value to it.index } }
    val matches = remember(apps, query, useOrder) {
        rankApps(apps, query, { useOrder[it.id] ?: Int.MAX_VALUE }, LaunchableApp::search)
    }
    val found = remember(state, locked, query) {
        HqMatches(
            hqSearchRows(state, locked, query),
            noteSearchRows(state, locked, query),
            eventSearchRows(state, locked, query, System.currentTimeMillis()),
        )
    }
    val ask = query.trim().takeIf { it.isNotEmpty() && apps.any { app -> app.packageName == HQ_PACKAGE } }
    val quick = remember(query) { quickAction(query) }
    val screens = remember(query) { systemScreens(query) }
    val keyboard = LocalSoftwareKeyboardController.current
    val context = LocalContext.current
    val dismiss = { keyboard?.hide(); close() }
    val launchMatch: (LaunchableApp) -> Unit = { app -> launch(app); dismiss() }
    val openRow: (HqSearchRow) -> Unit = { if (context.openHq(it.destination)) dismiss() }
    val openNote: (HqRecentNote) -> Unit = { if (context.openHqLink(noteHqLink(it.path))) dismiss() }
    val openEvent: () -> Unit = { if (context.openCalendarApp()) dismiss() }
    val askHq: (String) -> Unit = { if (context.askHq(it)) dismiss() }
    val done: (Boolean) -> Unit = { if (it) dismiss() else context.showMessage(R.string.search_action_failed) }
    val openScreen: (SystemScreen) -> Unit = { done(context.openScreen(it)) }
    val runQuick: (QuickAction) -> Unit = { action ->
        done(
            when (action) {
                is QuickAction.Sum -> context.copySum(action.result)
                is QuickAction.Dial -> context.dial(action.number)
                is QuickAction.Timer -> context.startTimer(action.seconds)
            },
        )
    }
    // Enter opens whatever is listed first.
    val submit: () -> Unit = {
        val app = matches.firstOrNull()
        val row = found.rows.firstOrNull()
        val note = found.notes.firstOrNull()
        when {
            quick != null -> runQuick(quick)
            app != null -> launchMatch(app)
            screens.isNotEmpty() -> openScreen(screens.first())
            row != null -> openRow(row)
            note != null -> openNote(note)
            found.events.isNotEmpty() -> openEvent()
            ask != null -> askHq(ask)
        }
    }
    val pane = stringResource(R.string.all_apps)

    Column(Modifier.fillMaxSize().imePadding().testTag("home-drawer").semantics { paneTitle = pane }) {
        Row(
            Modifier.readableWidth().padding(bottom = Tokens.Gap),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(Tokens.Gap),
        ) {
            DrawerSearchField(field, opening, Modifier.weight(1f)) { submit() }
            HomeButton(stringResource(R.string.close_all_apps), dismiss)
        }
        if (query.isBlank()) {
            if (style == HomeStyle.Minimal) AlphabeticalApps(apps, reduceMotion, launchMatch, loading = loading)
            else {
                if (loading) SearchHeading(stringResource(R.string.apps_loading))
                AppDrawerGrid(apps, arrangement, dismiss, launch)
            }
        } else {
            DrawerSearchResults(
                query, matches, found, ask, reduceMotion, launchMatch, openRow, openNote, openEvent, askHq,
                QuickRows(quick, screens, runQuick, openScreen), loading,
            )
        }
    }
}

/** What HQ has sent the phone that matches the query. */
private data class HqMatches(
    val rows: List<HqSearchRow>,
    val notes: List<HqRecentNote>,
    val events: List<HqCalendarEvent>,
)

/** What the words themselves can do, and the phone's own screens they name. */
private class QuickRows(
    val action: QuickAction?,
    val screens: List<SystemScreen>,
    val run: (QuickAction) -> Unit,
    val open: (SystemScreen) -> Unit,
)

@Composable
private fun DrawerSearchResults(
    query: String,
    apps: List<LaunchableApp>,
    found: HqMatches,
    ask: String?,
    reduceMotion: Boolean,
    launch: (LaunchableApp) -> Unit,
    openRow: (HqSearchRow) -> Unit,
    openNote: (HqRecentNote) -> Unit,
    openEvent: () -> Unit,
    askHq: (String) -> Unit,
    quick: QuickRows,
    loading: Boolean,
) {
    val context = LocalContext.current
    val list = remember { LazyListState() }
    LaunchedEffect(query) { list.scrollToItem(0) }
    LazyColumn(
        Modifier.readableWidth().fillMaxHeight(),
        state = list,
        overscrollEffect = if (reduceMotion) null else rememberOverscrollEffect(),
        flingBehavior = if (reduceMotion) NoScrollFling else ScrollableDefaults.flingBehavior(),
    ) {
        // With HQ installed the last row always offers to ask it; without, say so rather than show a blank screen.
        val nothing = !loading && quick.action == null && apps.isEmpty() && quick.screens.isEmpty() && ask == null &&
            found.rows.isEmpty() && found.notes.isEmpty() && found.events.isEmpty()
        if (nothing) item { SearchHeading(stringResource(R.string.search_nothing)) }
        quick.action?.let { action ->
            item {
                when (action) {
                    is QuickAction.Sum -> SearchRow("= ${action.result}", stringResource(R.string.search_copy_result)) {
                        quick.run(action)
                    }
                    is QuickAction.Dial -> SearchRow(stringResource(R.string.search_dial, action.number)) { quick.run(action) }
                    is QuickAction.Timer -> SearchRow(
                        stringResource(R.string.search_timer, context.timerLength(action.seconds)),
                    ) { quick.run(action) }
                }
            }
        }
        if (apps.isNotEmpty()) {
            item { SearchHeading(stringResource(R.string.search_apps)) }
            appRows(apps, launch)
        }
        // More apps may yet match, so their absence is not said before the list is in.
        if (loading) item { SearchHeading(stringResource(R.string.apps_loading)) }
        if (quick.screens.isNotEmpty()) {
            item { SearchHeading(stringResource(R.string.search_settings)) }
            items(quick.screens) { screen -> SearchRow(stringResource(screen.label)) { quick.open(screen) } }
        }
        if (found.rows.isNotEmpty()) {
            item { SearchHeading(stringResource(R.string.search_hq)) }
            items(found.rows) { row ->
                val status = when (row.destination) {
                    HqDestination.CHAT -> row.agentState?.label
                    HqDestination.TASKS -> R.string.search_task_running
                    HqDestination.INBOX -> R.string.search_waiting_for_you
                }
                SearchRow(row.title, row.taskTitle, status?.let { stringResource(it) }) { openRow(row) }
            }
        }
        if (found.notes.isNotEmpty()) {
            item { SearchHeading(stringResource(R.string.widget_recent_vault)) }
            items(found.notes) { note -> SearchRow(noteTitle(note), note.folder.ifBlank { null }) { openNote(note) } }
        }
        if (found.events.isNotEmpty()) {
            item { SearchHeading(stringResource(R.string.widget_calendar)) }
            items(found.events) { event ->
                val time = calendarTime(CalendarWidgetRow(event.startMs, event.allDay, event.title), System.currentTimeMillis())
                SearchRow(event.title, time) { openEvent() }
            }
        }
        if (ask != null) item {
            SearchRow(stringResource(R.string.search_ask_hq, ask)) { askHq(ask) }
        }
    }
}

internal fun LazyListScope.appRows(apps: List<LaunchableApp>, launch: (LaunchableApp) -> Unit) {
    items(apps, key = LaunchableApp::id) { app -> SearchRow(app.label, app = app) { launch(app) } }
}

internal fun LazyGridScope.appCells(apps: List<LaunchableApp>, launch: (LaunchableApp) -> Unit) {
    items(apps, key = LaunchableApp::id) { app -> SearchRow(app.label, app = app) { launch(app) } }
}

@Composable
internal fun SearchHeading(label: String) {
    BasicText(
        label,
        Modifier.padding(horizontal = Tokens.Inset, vertical = Tokens.Gap).semantics { heading() },
        TextStyle(fontFamily = Tokens.Font, color = Tokens.Muted, fontSize = SearchDetailSize),
    )
}

@Composable
private fun SearchRow(
    title: String,
    detail: String? = null,
    status: String? = null,
    app: LaunchableApp? = null,
    open: () -> Unit,
) {
    val secondary = TextStyle(fontFamily = Tokens.Font, color = Tokens.Muted, fontSize = SearchDetailSize)
    Column(
        Modifier.fillMaxWidth().heightIn(min = Tokens.TouchTarget).clip(RoundedCornerShape(Tokens.SmallRadius))
            .then(if (app != null) Modifier.appActions(app, open) else Modifier.clickable(role = Role.Button, onClick = open))
            .padding(horizontal = Tokens.Inset, vertical = Tokens.Gap),
        verticalArrangement = Arrangement.Center,
    ) {
        // The padding holds the dot clear of the last letter.
        val name = if (app == null) Modifier else Modifier.notifiedDot(app.packageName).padding(end = Tokens.Inset)
        BasicText(title, name, TextStyle(fontFamily = Tokens.Font, color = Tokens.Ink, fontSize = SearchTextSize))
        if (detail != null) BasicText(detail, style = secondary)
        if (status != null) BasicText(status, style = secondary)
    }
}

internal fun Context.openHq(destination: HqDestination): Boolean = openHqLink(destination.uri)

/**
 * Hands the typed words to HQ's capture sheet, opened on Chat, so they are not typed twice. Nothing is
 * sent until the owner taps there, and the same sheet can keep them as a note or a task instead.
 */
private fun Context.askHq(words: String): Boolean = runCatching {
    startActivity(
        Intent(Intent.ACTION_SEND).setClassName(HQ_PACKAGE, HQ_CAPTURE)
            .setType("text/plain").putExtra(Intent.EXTRA_TEXT, words).putExtra("mode", "chat")
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
    )
}.isSuccess || openHq(HqDestination.CHAT)

internal fun Context.openHqLink(link: String): Boolean = runCatching {
    startActivity(Intent(Intent.ACTION_VIEW, link.toUri()).setPackage(HQ_PACKAGE))
}.isSuccess
