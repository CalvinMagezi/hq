package online.agenthq.home

import android.content.pm.ShortcutInfo
import androidx.compose.foundation.pager.PagerState
import androidx.compose.ui.geometry.Offset
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

internal class HomeActions(
    private val repository: LauncherRepository,
    private val arrangement: HomeArrangement,
    private val pager: PagerState,
    private val scope: CoroutineScope,
    private val showError: (Int) -> Unit,
) {
    fun launch(app: LaunchableApp) {
        if (!repository.launch(app)) showError(R.string.app_launch_failed)
    }

    fun appInfo(app: LaunchableApp) {
        if (!repository.appInfo(app)) showError(R.string.app_info_failed)
    }

    fun shortcuts(app: LaunchableApp): List<ShortcutInfo> = repository.shortcuts(app)

    fun launchShortcut(shortcut: ShortcutInfo) {
        if (!repository.launchShortcut(shortcut)) showError(R.string.shortcut_launch_failed)
    }

    fun remove(press: HomePress) {
        val cell = press.target.cell ?: return
        edit { it.layout.remove(press.app.id, cell) }
    }

    fun addPage() {
        edit { it.layout.addPage() }
    }

    fun finishEditing() {
        if (homeStyle == HomeStyle.Minimal) {
            arrangement.editing = false
            return
        }
        if (!edit { it.layout.prunePages() }) return
        arrangement.editing = false
        val last = (repository.snapshot?.layout?.pageCount ?: 1).toPagerPage() - 1
        if (pager.currentPage > last) scope.launch { pager.scrollToPage(last) }
    }

    val homeStyle: HomeStyle get() = repository.homeStyle

    val todayWidgets: TodayWidgetVisibility get() = repository.todayWidgets

    fun toggleTodayWidget(widget: TodayWidget) {
        if (!repository.toggleTodayWidget(widget)) showError(R.string.widget_save_failed)
    }

    fun toggleHomeStyle() {
        val next = if (homeStyle == HomeStyle.Minimal) HomeStyle.Classic else HomeStyle.Minimal
        if (!repository.setHomeStyle(next)) {
            showError(R.string.layout_save_failed)
            return
        }
        arrangement.cancel()
        arrangement.editing = false
    }

    val rankedApps: List<String> get() = repository.rankedApps

    val favourites: HomeFavourites get() = repository.favourites

    fun toggleFavourite(app: LaunchableApp) {
        if (!repository.toggleFavourite(app)) showError(R.string.favourite_save_failed)
    }

    fun moveFavourite(id: String, target: String) {
        if (!repository.moveFavourite(id, target)) showError(R.string.favourite_save_failed)
    }

    val iconStyle: IconStyle get() = repository.iconStyle

    fun cycleIconStyle() {
        if (!repository.cycleIconStyle()) showError(R.string.icon_style_save_failed)
    }

    fun toggleMotion() {
        edit { it.layout.copy(reduceMotion = !it.layout.reduceMotion) }
    }

    fun drop(source: HomePress, position: Offset) {
        val destination = arrangement.hit(position, pager.currentPage.toHomePage(), drawer = false)?.cell ?: return
        val id = source.app.id
        val origin = source.target.cell
        edit { snapshot ->
            when {
                id !in snapshot.byId -> snapshot.layout
                origin != null -> snapshot.layout.move(id, origin, destination)
                destination is HomeCell.Grid -> snapshot.layout.addFromDrawer(id, destination)
                else -> snapshot.layout
            }
        }
    }

    fun dropWidget(source: WidgetPress, position: Offset) {
        val destination = arrangement.hit(position, pager.currentPage.toHomePage(), drawer = false)?.cell as? HomeCell.Grid ?: return
        edit { it.layout.moveWidget(source.widget.appWidgetId, destination) }
    }

    private fun edit(change: (LauncherSnapshot) -> HomeLayout): Boolean {
        if (repository.updateLayout(change)) return true
        showError(R.string.layout_save_failed)
        return false
    }
}
