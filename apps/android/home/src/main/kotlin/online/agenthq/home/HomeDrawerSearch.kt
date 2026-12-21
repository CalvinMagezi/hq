package online.agenthq.home

import android.content.Context
import android.content.Intent
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.ScrollableDefaults
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberOverscrollEffect
import androidx.compose.foundation.shape.CircleShape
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
import androidx.compose.ui.unit.sp
import androidx.core.net.toUri

internal enum class DrawerOpening { BROWSE, SEARCH }

private val SearchTextSize = 16.sp
private val SearchDetailSize = 12.sp

@Composable
internal fun HomeSearchPill(openSearch: () -> Unit) {
    Box(
        Modifier.fillMaxWidth().padding(top = Tokens.Gap, bottom = Tokens.Inset).heightIn(min = Tokens.TouchTarget)
            .clip(CircleShape).background(Tokens.Panel).clickable(role = Role.Button, onClick = openSearch)
            .padding(horizontal = Tokens.Inset),
        contentAlignment = Alignment.CenterStart,
    ) {
        BasicText(
            stringResource(R.string.home_search),
            style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Ink, fontSize = SearchTextSize),
        )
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
    close: () -> Unit,
    launch: (LaunchableApp) -> Unit,
) {
    val field = remember { TextFieldState() }
    val query = field.text.toString()
    val matches = remember(apps, query) { rankApps(apps, query, LaunchableApp::label) }
    val keyboard = LocalSoftwareKeyboardController.current
    val context = LocalContext.current
    val dismiss = { keyboard?.hide(); close() }
    val launchMatch: (LaunchableApp) -> Unit = { app -> launch(app); dismiss() }
    val pane = stringResource(R.string.all_apps)

    Column(Modifier.fillMaxSize().imePadding().testTag("home-drawer").semantics { paneTitle = pane }) {
        Row(
            Modifier.fillMaxWidth().padding(bottom = Tokens.Gap),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(Tokens.Gap),
        ) {
            DrawerSearchField(field, opening, Modifier.weight(1f)) { matches.firstOrNull()?.let(launchMatch) }
            HomeButton(stringResource(R.string.close_all_apps), dismiss)
        }
        if (query.isBlank()) {
            if (style == HomeStyle.Minimal) AlphabeticalApps(apps, reduceMotion, launchMatch)
            else AppDrawerGrid(apps, arrangement, dismiss, launch)
        } else {
            val hqRows = remember(state, locked, query) { hqSearchRows(state, locked, query) }
            val ask = query.takeIf { apps.any { app -> app.packageName == HQ_PACKAGE } }
            DrawerSearchResults(query, matches, hqRows, ask, reduceMotion, launchMatch) { destination ->
                if (context.openHq(destination)) dismiss()
            }
        }
    }
}

@Composable
internal fun AlphabeticalApps(apps: List<LaunchableApp>, reduceMotion: Boolean, launch: (LaunchableApp) -> Unit) {
    val title = stringResource(R.string.all_apps)
    LazyColumn(
        Modifier.fillMaxSize().semantics { paneTitle = title },
        overscrollEffect = if (reduceMotion) null else rememberOverscrollEffect(),
        flingBehavior = if (reduceMotion) NoScrollFling else ScrollableDefaults.flingBehavior(),
    ) {
        item { SearchHeading(title) }
        appRows(apps, launch)
    }
}

@Composable
private fun DrawerSearchResults(
    query: String,
    apps: List<LaunchableApp>,
    hqRows: List<HqSearchRow>,
    ask: String?,
    reduceMotion: Boolean,
    launch: (LaunchableApp) -> Unit,
    openHq: (HqDestination) -> Unit,
) {
    val list = remember { LazyListState() }
    LaunchedEffect(query) { list.scrollToItem(0) }
    LazyColumn(
        Modifier.fillMaxSize(),
        state = list,
        overscrollEffect = if (reduceMotion) null else rememberOverscrollEffect(),
        flingBehavior = if (reduceMotion) NoScrollFling else ScrollableDefaults.flingBehavior(),
    ) {
        if (apps.isNotEmpty()) {
            item { SearchHeading(stringResource(R.string.search_apps)) }
            appRows(apps, launch)
        }
        if (hqRows.isNotEmpty()) {
            item { SearchHeading(stringResource(R.string.search_hq)) }
            items(hqRows) { row ->
                val status = when (row.destination) {
                    HqDestination.CHAT -> row.agentState?.label
                    HqDestination.TASKS -> R.string.search_task_running
                    HqDestination.INBOX -> R.string.search_approval_pending
                }
                SearchRow(row.title, row.taskTitle, status?.let { stringResource(it) }) { openHq(row.destination) }
            }
        }
        if (ask != null) item {
            SearchRow(stringResource(R.string.search_ask_hq, ask)) { openHq(HqDestination.CHAT) }
        }
    }
}

private fun LazyListScope.appRows(apps: List<LaunchableApp>, launch: (LaunchableApp) -> Unit) {
    items(apps, key = LaunchableApp::id) { app -> SearchRow(app.label, app = app) { launch(app) } }
}

@Composable
private fun SearchHeading(label: String) {
    BasicText(
        label,
        Modifier.padding(Tokens.Gap).semantics { heading() },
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
        Modifier.fillMaxWidth().heightIn(min = Tokens.TouchTarget)
            .then(if (app != null) Modifier.appActions(app, open) else Modifier.clickable(role = Role.Button, onClick = open))
            .padding(horizontal = Tokens.Gap, vertical = Tokens.Gap),
        verticalArrangement = Arrangement.Center,
    ) {
        BasicText(title, style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Ink, fontSize = SearchTextSize))
        if (detail != null) BasicText(detail, style = secondary)
        if (status != null) BasicText(status, style = secondary)
    }
}

internal fun Context.openHq(destination: HqDestination): Boolean = openHqLink(destination.uri)

internal fun Context.openHqLink(link: String): Boolean = runCatching {
    startActivity(Intent(Intent.ACTION_VIEW, link.toUri()).setPackage(HQ_PACKAGE))
}.isSuccess
