package example.hq.spike.ui.settings

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.SecureFlagPolicy
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import example.hq.spike.R
import example.hq.spike.data.HqServices
import example.hq.spike.data.HqUnavailable
import example.hq.spike.finance.AndroidSmsReader
import example.hq.spike.finance.FinanceLimits
import example.hq.spike.finance.FinanceOriginalSms
import example.hq.spike.finance.FinancePrefs
import example.hq.spike.finance.FinanceProblem
import example.hq.spike.finance.FinanceReadException
import example.hq.spike.finance.FinanceReview
import example.hq.spike.finance.FinanceReviewFields
import example.hq.spike.finance.FinanceReviewResult
import example.hq.spike.finance.FinanceReviewRow
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.shell.rememberLeaveTyped
import example.hq.spike.ui.theme.HqKeyboard
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray

internal class ReviewDraft(val row: FinanceReviewRow) {
    var fields by mutableStateOf(FinanceReviewFields(row.category, row.flow))
    var selected by mutableStateOf(false)
}

internal class ReviewState(
    private val loadRows: suspend () -> List<FinanceReviewRow>,
    private val submitEdits: suspend (JSONArray) -> List<FinanceReviewResult>,
) {
    var drafts by mutableStateOf(emptyList<ReviewDraft>())
        private set
    var unresolved by mutableStateOf(emptyList<Pair<FinanceReviewRow, FinanceReviewResult>>())
        private set
    var busy by mutableStateOf(true)
        private set
    var error by mutableStateOf<Int?>(null)
        private set

    suspend fun load() = request { reload() }

    suspend fun confirm(selected: List<ReviewDraft>) {
        if (busy || selected.isEmpty()) return
        request {
            val edits = JSONArray(selected.map { it.row.confirmation(it.fields) })
            val results = withContext(Dispatchers.IO) { submitEdits(edits) }
            val outcomes = selected.zip(results)
            unresolved = outcomes.mapNotNull { (draft, result) ->
                if (result == FinanceReviewResult.Applied) null else draft.row to result
            }
            drafts = drafts - outcomes.filter { it.second == FinanceReviewResult.Applied }.map { it.first }.toSet()
            reload()
        }
    }

    private suspend fun reload() {
        val previous = drafts.groupBy { it.row.key }
        val rows = withContext(Dispatchers.IO) { loadRows() }
        val keyCounts = rows.groupingBy { it.key }.eachCount()
        drafts = rows.map { row ->
            val draft = ReviewDraft(row)
            val old = previous[row.key]?.singleOrNull()
            if (old != null && keyCounts[row.key] == 1) {
                draft.fields = FinanceReviewFields(
                    category = old.fields.category.takeIf { it != old.row.category } ?: row.category,
                    flow = old.fields.flow.takeIf { it != old.row.flow } ?: row.flow,
                )
            }
            draft
        }
    }

    private suspend fun request(work: suspend () -> Unit) {
        busy = true
        error = null
        try {
            work()
        } catch (e: HqUnavailable) {
            error = FinanceProblem.from(e).messageRes
        } finally {
            busy = false
        }
    }
}

@Composable
internal fun FinanceReviewPage() {
    val context = LocalContext.current.applicationContext
    val state = remember(context) {
        val client = HqServices.get(context).background
        ReviewState(client::financeReview, client::postFinanceReview)
    }
    val scope = rememberCoroutineScope()
    var opened by remember { mutableStateOf<ReviewDraft?>(null) }
    LaunchedEffect(state) { state.load() }
    LifecycleEventEffect(Lifecycle.Event.ON_STOP) { opened = null }

    val selected = state.drafts.filter { it.selected }
    val canEdit = !state.busy && state.error == null
    Column {
        ReviewActions(state, selected.size, refresh = { scope.launch { state.load() } }) {
            scope.launch { state.confirm(selected) }
        }
        LazyColumn(Modifier.weight(1f)) {
            items(state.unresolved) { (row, result) ->
                Notice(
                    stringResource(R.string.finance_review_not_applied, reviewTitle(row), reviewResult(result)),
                    HqIcons.Info, warn = true,
                )
            }
            items(state.drafts) { draft ->
                ReviewRow(draft, canEdit, selected.size < FinanceLimits.MAX_MESSAGES_LIMIT) { opened = draft }
            }
        }
    }
    opened?.let { draft ->
        ReviewEditor(draft, dismiss = { opened = null }) { fields, confirm ->
            draft.fields = fields
            opened = null
            if (confirm) scope.launch { state.confirm(listOf(draft)) }
        }
    }
}

@Composable
private fun ReviewActions(state: ReviewState, selected: Int, refresh: () -> Unit, confirm: () -> Unit) {
    val error = state.error
    when {
        state.busy -> Notice(stringResource(R.string.finance_review_loading), HqIcons.Info)
        error != null -> {
            Notice(stringResource(error), HqIcons.Info, warn = true)
            Column(Modifier.padding(horizontal = 16.dp, vertical = 12.dp)) {
                CardButton(stringResource(R.string.notice_action_try_again), false, refresh)
            }
        }
        state.drafts.isEmpty() -> Notice(stringResource(R.string.finance_review_empty), HqIcons.Check)
        selected > 0 -> Column(Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) {
            CardButton(stringResource(R.string.finance_review_bulk_confirm, selected), true, confirm)
        }
    }
}

@Composable
private fun ReviewRow(draft: ReviewDraft, enabled: Boolean, canSelectMore: Boolean, open: () -> Unit) {
    val title = reviewTitle(draft.row)
    Group {
        Row(Modifier.padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Checkbox(
                draft.selected,
                { draft.selected = it },
                enabled = enabled && (canSelectMore || draft.selected),
                modifier = Modifier.semantics { contentDescription = title },
            )
            Column(
                Modifier.weight(1f).clickable(enabled = enabled, role = Role.Button, onClick = open)
                    .padding(vertical = 12.dp),
            ) {
                Text(title, style = HqType.BodyBold, color = Mts.Ink)
                Text(
                    stringResource(R.string.finance_review_detail, draft.fields.category, flowLabel(draft.fields.flow)),
                    style = HqType.BodySm, color = Mts.InkMuted,
                )
            }
        }
    }
}

@Composable
private fun ReviewEditor(draft: ReviewDraft, dismiss: () -> Unit, save: (FinanceReviewFields, Boolean) -> Unit) {
    val context = LocalContext.current.applicationContext
    var fields by remember(draft) { mutableStateOf(draft.fields) }
    var original by remember(draft) { mutableStateOf<String?>(null) }
    var smsState by remember(draft) { mutableStateOf(R.string.finance_review_sms_loading) }
    LaunchedEffect(draft) {
        val reader = AndroidSmsReader(context)
        if (!FinancePrefs(context).isEnabled() || !reader.hasPermission()) {
            smsState = R.string.finance_review_sms_disabled
            return@LaunchedEffect
        }
        try {
            original = withContext(Dispatchers.IO) { FinanceOriginalSms.find(reader, draft.row) }
            smsState = R.string.finance_review_sms_missing
        } catch (_: FinanceReadException) {
            smsState = R.string.finance_review_sms_failed
        }
    }
    val valid = fields.validFor(draft.row)
    val leave = rememberLeaveTyped(fields != draft.fields, busy = false, dismiss)
    AlertDialog(
        onDismissRequest = leave,
        properties = DialogProperties(securePolicy = SecureFlagPolicy.SecureOn),
        title = { Text(reviewTitle(draft.row)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    fields.category, { fields = fields.copy(category = it) },
                    label = { Text(stringResource(R.string.finance_review_category)) },
                    singleLine = true, isError = !valid, keyboardOptions = HqKeyboard.Plain,
                    supportingText = if (valid) null else {
                        { Text(stringResource(R.string.finance_review_category_invalid)) }
                    },
                )
                ReviewFlow(fields.flow) { fields = fields.copy(flow = it) }
                Text(stringResource(R.string.finance_review_original), style = HqType.BodyBold)
                Text(original ?: stringResource(smsState), style = HqType.BodySm)
            }
        },
        confirmButton = {
            TextButton(enabled = valid, onClick = { save(fields, true) }) {
                Text(stringResource(R.string.finance_review_confirm))
            }
        },
        dismissButton = {
            TextButton(enabled = valid, onClick = { save(fields, false) }) {
                Text(stringResource(R.string.finance_review_keep_edits))
            }
        },
    )
}

@Composable
private fun ReviewFlow(flow: String, change: (String) -> Unit) {
    var expanded by remember { mutableStateOf(false) }
    Box {
        CardButton(stringResource(R.string.finance_review_flow, flowLabel(flow)), false) { expanded = true }
        DropdownMenu(expanded, { expanded = false }) {
            FinanceReview.flows.forEach { option ->
                DropdownMenuItem(text = { Text(flowLabel(option)) }, onClick = {
                    change(option)
                    expanded = false
                })
            }
        }
    }
}

@Composable
private fun reviewTitle(row: FinanceReviewRow): String =
    stringResource(
        R.string.finance_review_row, listOf(row.date, row.time).filter { it.isNotBlank() }.joinToString(" "),
        row.provider.uppercase(), row.amount, row.transactionId.ifBlank { stringResource(R.string.finance_review_no_id) },
    )

@Composable
private fun flowLabel(flow: String): String = stringResource(when (flow) {
    "inflow" -> R.string.finance_flow_inflow
    "outflow" -> R.string.finance_flow_outflow
    "cashout" -> R.string.finance_flow_cashout
    "loan_in" -> R.string.finance_flow_loan_in
    "loan_out" -> R.string.finance_flow_loan_out
    else -> R.string.finance_flow_unknown
})

@Composable
private fun reviewResult(result: FinanceReviewResult): String = stringResource(when (result) {
    FinanceReviewResult.Stale -> R.string.finance_review_stale
    FinanceReviewResult.Missing -> R.string.finance_review_missing
    FinanceReviewResult.Ambiguous -> R.string.finance_review_ambiguous
    FinanceReviewResult.Applied -> R.string.finance_review_confirmed
})
