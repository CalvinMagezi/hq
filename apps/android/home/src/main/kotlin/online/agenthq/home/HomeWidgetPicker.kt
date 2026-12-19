package online.agenthq.home

import android.appwidget.AppWidgetProviderInfo
import android.content.Context
import android.os.Build
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.core.graphics.drawable.toBitmap
import java.text.Collator

private data class WidgetChoice(val info: AppWidgetProviderInfo, val label: String)
private data class WidgetGroup(val appLabel: String, val choices: List<WidgetChoice>)

@Composable
internal fun HomeWidgetPicker(
    host: HomeWidgetHost,
    close: () -> Unit,
    choose: (AppWidgetProviderInfo) -> Unit,
) {
    val context = LocalContext.current
    val groups = remember(host, context) { widgetGroups(context, host.providers()) }
    Dialog(onDismissRequest = close) {
        Column(
            Modifier.background(Tokens.Panel, RoundedCornerShape(Tokens.LargeRadius)).padding(Tokens.Inset),
        ) {
            BasicText(stringResource(R.string.add_widget), style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Ink, fontSize = 20.sp))
            LazyColumn(Modifier.weight(1f, fill = false).fillMaxWidth()) {
                if (groups.isEmpty()) item {
                    BasicText(stringResource(R.string.no_widgets), style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Muted))
                }
                groups.forEach { group ->
                    item {
                        BasicText(group.appLabel, Modifier.padding(top = Tokens.Gap), TextStyle(fontFamily = Tokens.Font, color = Tokens.Muted))
                    }
                    items(group.choices, key = { it.info.provider.flattenToString() }) { choice ->
                        WidgetPickerRow(choice) { choose(choice.info) }
                    }
                }
            }
            HomeButton(stringResource(R.string.close_all_apps), close, Modifier.align(Alignment.End))
        }
    }
}

@Composable
private fun WidgetPickerRow(choice: WidgetChoice, choose: () -> Unit) {
    val context = LocalContext.current
    val pixels = with(LocalDensity.current) { Tokens.TouchTarget.roundToPx() }
    val density = LocalResources.current.displayMetrics.densityDpi
    val image = remember(choice, context, pixels, density) {
        runCatching {
            choice.info.loadPreviewImage(context, density)?.toBitmap(pixels, pixels)?.asImageBitmap()
        }.getOrNull()
    }
    Row(
        Modifier.fillMaxWidth().heightIn(min = Tokens.TouchTarget).clickable(role = Role.Button, onClick = choose),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(Tokens.Gap),
    ) {
        if (image != null) Image(image, null, Modifier.size(Tokens.TouchTarget))
        BasicText(choice.label, style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Ink, fontSize = 16.sp))
    }
}

private fun widgetGroups(context: Context, providers: List<AppWidgetProviderInfo>): List<WidgetGroup> {
    val packageManager = context.packageManager
    val collator = Collator.getInstance(context.resources.configuration.locales[0])
    return providers.groupBy { it.provider.packageName }.map { (packageName, members) ->
        val appLabel = runCatching {
            val app = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                members.first().activityInfo.applicationInfo
            } else {
                packageManager.getApplicationInfo(packageName, 0)
            }
            app.loadLabel(packageManager).toString()
        }.getOrDefault(packageName)
        val choices = members.map { info ->
            val label = runCatching { info.loadLabel(packageManager) }.getOrNull().orEmpty()
            WidgetChoice(info, label.ifBlank { appLabel })
        }.sortedWith(compareBy(collator, WidgetChoice::label))
        WidgetGroup(appLabel, choices)
    }.sortedWith(compareBy(collator, WidgetGroup::appLabel))
}
