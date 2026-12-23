package online.agenthq.home

import android.app.Activity
import android.app.ActivityOptions
import android.appwidget.AppWidgetHost
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProviderInfo
import android.content.ComponentName
import android.content.Intent
import android.os.Build
import android.os.Bundle
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue

private const val HOME_WIDGET_HOST_ID = 105
private const val REQUEST_WIDGET_BIND = 1051
private const val REQUEST_WIDGET_CONFIGURE = 1052
private const val PENDING_WIDGET = "pendingWidget"
private const val WIDGET_ID = "id"
private const val WIDGET_PROVIDER = "provider"
private const val WIDGET_PAGE = "page"
private const val WIDGET_COLUMNS = "columns"
private const val WIDGET_ROWS = "rows"
private const val WIDGET_REQUEST = "request"

internal class HomeWidgetHost(
    private val activity: HomeActivity,
    private val repository: LauncherRepository,
    savedState: Bundle?,
) {
    private val manager = AppWidgetManager.getInstance(activity)
    private val host = object : AppWidgetHost(activity, HOME_WIDGET_HOST_ID) {
        override fun onProvidersChanged() = repository.refresh()
        override fun onAppWidgetRemoved(appWidgetId: Int) = repository.refresh()
    }
    private var pending = PendingWidget.restore(savedState)
        ?.takeUnless { repository.storedWidgetIds()?.contains(it.id) == true }
    var adding by mutableStateOf(pending != null)
        private set
    var addedPage by mutableStateOf<Int?>(null)
        private set

    fun start() {
        host.startListening()
        // A failed layout read cannot distinguish saved widgets from abandoned IDs.
        val placed = repository.storedWidgetIds() ?: return
        host.appWidgetIds.filter { it !in placed && it != pending?.id }.forEach(::delete)
    }

    fun stop() = host.stopListening()

    fun save(state: Bundle) {
        pending?.let { state.putBundle(PENDING_WIDGET, it.save()) }
    }

    fun providers(): List<AppWidgetProviderInfo> = manager.installedProviders.orEmpty()

    fun isValid(widget: HomeWidgetPlacement): Boolean = info(widget) != null

    fun info(widget: HomeWidgetPlacement): AppWidgetProviderInfo? =
        manager.getAppWidgetInfo(widget.appWidgetId)?.takeIf { it.provider.flattenToString() == widget.provider }

    fun createView(widget: HomeWidgetPlacement, info: AppWidgetProviderInfo) =
        host.createView(activity, widget.appWidgetId, info)

    @Suppress("DEPRECATION")
    fun add(info: AppWidgetProviderInfo, page: Int, span: WidgetSpan) {
        if (pending != null) return
        val id = runCatching { host.allocateAppWidgetId() }.getOrDefault(AppWidgetManager.INVALID_APPWIDGET_ID)
        if (id <= AppWidgetManager.INVALID_APPWIDGET_ID) {
            activity.showMessage(R.string.widget_add_failed)
            return
        }
        setPending(PendingWidget(id, info.provider, page, span, REQUEST_WIDGET_BIND))
        val started = runCatching {
            if (manager.bindAppWidgetIdIfAllowed(id, info.provider)) {
                configureOrPlace()
            } else {
                val intent = Intent(AppWidgetManager.ACTION_APPWIDGET_BIND)
                    .putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, id)
                    .putExtra(AppWidgetManager.EXTRA_APPWIDGET_PROVIDER, info.provider)
                activity.startActivityForResult(intent, REQUEST_WIDGET_BIND)
            }
        }
        if (started.isFailure) cancel(failed = true)
    }

    fun result(request: Int, result: Int) {
        if (request != pending?.request) return
        if (result != Activity.RESULT_OK) {
            cancel()
            return
        }
        val handled = runCatching {
            if (request == REQUEST_WIDGET_BIND) configureOrPlace() else place()
        }
        if (handled.isFailure) cancel(failed = true)
    }

    private fun configureOrPlace() {
        val widget = pending ?: return
        val bound = manager.getAppWidgetInfo(widget.id)
        when {
            bound?.provider != widget.provider -> cancel(failed = true)
            bound.configure == null -> place()
            else -> {
                setPending(widget.copy(request = REQUEST_WIDGET_CONFIGURE))
                host.startAppWidgetConfigureActivityForResult(
                    activity, widget.id, 0, REQUEST_WIDGET_CONFIGURE, widgetConfigurationOptions(),
                )
            }
        }
    }

    // Android may have closed home while the widget was being set up, and then the layout is still on its way.
    private fun place() = repository.whenReady { if (runCatching(::placeNow).isFailure) cancel(failed = true) }

    private fun placeNow() {
        val widget = pending ?: return
        if (manager.getAppWidgetInfo(widget.id)?.provider != widget.provider) {
            cancel(failed = true)
            return
        }
        if (!repository.updateLayout { it.layout.addWidget(widget.id, widget.provider.flattenToString(), widget.page, widget.span) }) {
            cancel()
            activity.showMessage(R.string.layout_save_failed)
            return
        }
        setPending(null)
        addedPage = repository.snapshot?.layout?.widgets?.firstOrNull { it.appWidgetId == widget.id }?.page
    }

    fun consumeAddedPage() {
        addedPage = null
    }

    fun remove(widget: HomeWidgetPlacement) {
        if (!repository.updateLayout { it.layout.removeWidget(widget.appWidgetId) }) {
            activity.showMessage(R.string.layout_save_failed)
            return
        }
        delete(widget.appWidgetId)
    }

    private fun cancel(failed: Boolean = false) {
        val widget = pending
        setPending(null)
        widget?.let { delete(it.id) }
        if (failed) activity.showMessage(R.string.widget_add_failed)
    }

    private fun delete(id: Int) {
        runCatching { host.deleteAppWidgetId(id) }
    }

    private fun setPending(widget: PendingWidget?) {
        pending = widget
        adding = widget != null
    }
}

@Suppress("DEPRECATION")
private fun widgetConfigurationOptions(): Bundle? {
    // Android 14+ requires opting in when sending the system's configure intent.
    val mode = when {
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.BAKLAVA -> ActivityOptions.MODE_BACKGROUND_ACTIVITY_START_ALLOW_IF_VISIBLE
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE -> ActivityOptions.MODE_BACKGROUND_ACTIVITY_START_ALLOWED
        else -> return null
    }
    return ActivityOptions.makeBasic().setPendingIntentBackgroundActivityStartMode(mode).toBundle()
}

private data class PendingWidget(
    val id: Int,
    val provider: ComponentName,
    val page: Int,
    val span: WidgetSpan,
    val request: Int,
) {
    fun save() = Bundle().apply {
        putInt(WIDGET_ID, id)
        putString(WIDGET_PROVIDER, provider.flattenToString())
        putInt(WIDGET_PAGE, page)
        putInt(WIDGET_COLUMNS, span.columns)
        putInt(WIDGET_ROWS, span.rows)
        putInt(WIDGET_REQUEST, request)
    }

    companion object {
        fun restore(state: Bundle?): PendingWidget? {
            val saved = state?.getBundle(PENDING_WIDGET) ?: return null
            val provider = saved.getString(WIDGET_PROVIDER)?.let(ComponentName::unflattenFromString) ?: return null
            return PendingWidget(
                saved.getInt(WIDGET_ID), provider, saved.getInt(WIDGET_PAGE),
                WidgetSpan(saved.getInt(WIDGET_COLUMNS), saved.getInt(WIDGET_ROWS)), saved.getInt(WIDGET_REQUEST),
            )
        }
    }
}
