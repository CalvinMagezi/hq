package example.hq.spike.ui.usage

import example.hq.spike.R
import example.hq.spike.ui.settings.SettingsWords
import example.hq.spike.ui.shell.Words
import java.time.Instant
import java.time.ZoneId
import kotlin.math.roundToInt
import org.json.JSONArray
import org.json.JSONObject

/** One figure of what was spent: "Today" and "$0.84". */
data class SpentFigure(val label: String, val amount: String)

/**
 * The daily limit as the sheet draws it: its title and what is used, the bar, where it stands, and when it resets.
 * [stand] is the same sentence the Spending page says ("Within the limit · resets in 18 h"); [reset] names midnight UTC
 * in the owner's own time, and is null for a limit that does not reset at midnight UTC.
 */
data class DailyLimit(val title: String, val used: String, val fraction: Float, val meter: String, val tone: LineTone, val stand: String, val reset: String?)

/** One allowance window on the usage sheet: "5 hours", "12% used", bar fraction, tone, and reset text. */
data class WindowRow(val label: String, val used: String, val fraction: Float, val tone: LineTone, val reset: String?)

/** What one model used in the last 30 days: its name, then tokens in, the share from cache and tokens out. */
data class ModelTokensRow(val model: String, val line: String)

/**
 * Everything the usage sheet says, read from what the usage routes already answered. A field is null or empty when HQ has no
 * source for it, and the sheet then leaves that row out instead of guessing: [left] is what is left on the service, [spent] the
 * figures it has for today, this week and this month, [limit] the daily limit when one is set.
 */
data class UsageDetail(
    val provider: String,
    val model: String?,
    val left: String?,
    val leftWords: String?,
    /** What the service says about itself when it gives no balance ("No key set"); null when [left] shows. */
    val status: String?,
    val spent: List<SpentFigure>,
    /** Says where the spent figures come from when they are HQ's own record rather than the provider's. */
    val spentNote: String?,
    val local: Boolean,
    val localNote: String?,
    val limit: DailyLimit?,
    val windows: List<WindowRow> = emptyList(),
    val models: List<ModelTokensRow> = emptyList(),
    /** Where the owner reads what is left on a plan that tells apps nothing about it. */
    val planUsageUrl: String? = null,
)

/** The words of the usage sheet and the More menu's spending line, built from a [UsageSnapshot] the way the usage line is. */
object UsageSheetWords {
    private const val SECONDS_PER_HOUR = 3600.0
    private const val SECONDS_PER_DAY = 86_400L
    private const val PERCENT = 100.0

    private fun JSONObject?.arr(name: String): JSONArray? = this?.optJSONArray(name)
    private fun JSONObject?.obj(name: String): JSONObject? = this?.optJSONObject(name)
    private fun JSONArray?.items(): List<JSONObject> = if (this == null) emptyList() else (0 until length()).mapNotNull { optJSONObject(it) }
    private fun JSONObject?.num(name: String): Double? = this?.takeIf { has(name) && !isNull(name) }?.optDouble(name)?.takeIf { it.isFinite() }
    private fun JSONObject?.text(name: String): String? = this?.takeIf { has(name) && !isNull(name) }?.optString(name)?.takeIf { it.isNotBlank() }

    /** "Africa/Kampala" reads "Kampala", "America/Argentina/Buenos_Aires" reads "Buenos Aires"; a zone with no city in its name has none. */
    fun city(zone: ZoneId): String? = zone.id.takeIf { '/' in it }?.substringAfterLast('/')?.replace('_', ' ')

    /**
     * The sheet for what the server last said, or null when no usage route answered. [now] and [zone] are the phone's clock: the
     * time left to the reset and the owner's local time of midnight UTC are read from them.
     */
    fun detail(w: Words, s: UsageSnapshot, now: Instant = Instant.now(), zone: ZoneId = ZoneId.systemDefault()): UsageDetail? {
        if (s.settings == null && s.providers == null && s.copilot == null && s.budgets == null) return null
        val chain = UsageWords.chain(s.settings, s.providers)
        val model = UsageWords.activeModel(s.settings) ?: chain.firstOrNull()?.model?.takeIf { it.isNotBlank() }
        val service = UsageWords.shownService(w, s)
        val row = service?.row
        val status = row.text("status")
        if (UsageWords.onPhone(s, chain.firstOrNull()) || status == "local") {
            return UsageDetail(UsageWords.LOCAL_PROVIDER, model, null, null, null, emptyList(), null, true, w.s(R.string.usage_sheet_local), null, models = modelRows(w, s.providers))
        }
        val provider = service?.provider ?: w.s(R.string.usage_line_who_hq)
        val plan = service?.provider == UsageWords.COPILOT && UsageWords.copilotChip(s.copilot) != null
        val left = if (plan) s.copilot.obj("quota").num("remaining")?.let(UsageWords::compact) else UsageWords.leftText(row.obj("provider"))
        val leftWords = left?.let { w.s(if (plan) R.string.usage_sheet_left_requests else R.string.usage_sheet_left) }
        // The ChatGPT plan has no money and no balance to show: tokens HQ used, and why that is all.
        val chatgpt = UsageWords.isPlan(row)
        val (spent, fromRecord) = if (plan) {
            emptyList<SpentFigure>() to false
        } else if (chatgpt) {
            listOf("today" to R.string.usage_sheet_today, "week" to R.string.usage_sheet_week)
                .map { (key, label) -> SpentFigure(w.s(label), w.s(R.string.usage_sheet_tokens, UsageWords.compact(UsageWords.tokens(row, key)))) } to true
        } else {
            spentFigures(w, row)
        }
        val windows = windowRows(w, row.obj("provider"), now, zone)
        return UsageDetail(
            provider = provider,
            model = model,
            left = left,
            leftWords = leftWords,
            status = if (chatgpt && status == "empty") {
                w.s(R.string.usage_line_limit, provider)
            } else if (left == null && windows.isEmpty()) {
                UsageWords.statusWords(w, status).takeIf { it.isNotBlank() }
            } else {
                null
            },
            spent = spent,
            spentNote = if (chatgpt) w.s(R.string.usage_sheet_plan_note) else if (fromRecord && spent.isNotEmpty()) w.s(R.string.usage_sheet_record) else null,
            local = false,
            localNote = null,
            limit = dailyLimit(w, s.budgets, chain.firstOrNull()?.backend, now, zone),
            planUsageUrl = if (chatgpt) UsageWords.CHATGPT_USAGE_URL else null,
            windows = windows,
            models = modelRows(w, s.providers),
        )
    }

    private fun modelRows(w: Words, providers: JSONObject?): List<ModelTokensRow> =
        providers.arr("models").items().mapNotNull { m ->
            val name = m.text("model") ?: return@mapNotNull null
            val input = m.num("input_tokens") ?: 0.0
            val cached = if (input > 0.0) ((m.num("cache_read_tokens") ?: 0.0) / input * PERCENT).roundToInt().coerceIn(0, 100) else 0
            val output = UsageWords.compact(m.num("output_tokens") ?: 0.0)
            val stored = m.num("cache_write_tokens") ?: 0.0
            val line = if (stored > 0.0) {
                w.s(R.string.usage_models_row_stored, UsageWords.compact(input), "$cached%", output, UsageWords.compact(stored))
            } else {
                w.s(R.string.usage_models_row, UsageWords.compact(input), "$cached%", output)
            }
            ModelTokensRow(name, line)
        }

    private fun windowRows(w: Words, reading: JSONObject?, now: Instant, zone: ZoneId): List<WindowRow> =
        UsageWords.windows(reading).map { win ->
            val pct = "${win.usedPercent.roundToInt()}%"
            val usedText = w.s(R.string.usage_window_used, pct)
            val used = if (win.rateLimited) "$usedText · ${w.s(R.string.usage_window_rate_limited)}" else usedText
            val tone = when {
                win.rateLimited || win.usedPercent >= PERCENT -> LineTone.Danger
                win.usedPercent >= 80.0 -> LineTone.Warn
                else -> LineTone.Good
            }
            val reset = win.resetsAt?.let { iso ->
                runCatching { Instant.parse(iso) }.getOrNull()?.let { at ->
                    val hours = maxOf(0.0, (at.epochSecond - now.epochSecond) / SECONDS_PER_HOUR)
                    val whenText = if (hours < 24.0) SettingsWords.span(w, hours) else w.clock(at, zone)
                    w.s(R.string.usage_window_resets, whenText)
                }
            }
            WindowRow(
                label = UsageWords.windowLabel(w, win.name),
                used = used,
                fraction = (win.usedPercent / PERCENT).coerceIn(0.0, 1.0).toFloat(),
                tone = tone,
                reset = reset,
            )
        }

    /**
     * Today, this week and this month. The provider's own figures when it gives any (a figure it leaves out is left out here too),
     * else HQ's own record of the calls it made, which says so. Nothing for a row the server did not send.
     */
    private fun spentFigures(w: Words, row: JSONObject?): Pair<List<SpentFigure>, Boolean> {
        val own = row.obj("provider").obj("spend")
        val fromProvider = own != null && listOf("today", "week", "month").any { own.num(it) != null }
        val source = if (fromProvider) own else row.obj("ledger")
        val figures = listOf("today" to R.string.usage_sheet_today, "week" to R.string.usage_sheet_week, "month" to R.string.usage_sheet_month)
            .mapNotNull { (key, label) -> source.num(key)?.let { SpentFigure(w.s(label), UsageWords.usd(it)) } }
        return figures to !fromProvider
    }

    /**
     * The daily limit: the one that covers all AI spending, else the one set for the service HQ tries first. When several qualify,
     * the one closest to its limit. Null when no daily limit is set, and the sheet then has no bar.
     */
    private fun dailyLimit(w: Words, budgets: JSONObject?, backend: String?, now: Instant, zone: ZoneId): DailyLimit? {
        val days = budgets.arr("budgets").items().filter { it.optString("period") == "day" && it.num("limit_usd") != null }
        val global = days.filter { it.optString("scope").let { scope -> scope.isBlank() || scope == "global" } }
        val own = days.filter { backend != null && it.optString("scope") == "provider:$backend" }
        val b = (global.ifEmpty { own }).maxByOrNull { it.optDouble("pct", 0.0) } ?: return null
        val limit = b.num("limit_usd") ?: return null
        val spent = b.num("spent_usd") ?: 0.0
        val pct = b.num("pct") ?: if (limit > 0.0) spent / limit * PERCENT else 0.0
        val tone = when (b.optString("state")) { "warning", "warn" -> LineTone.Warn; "exceeded", "blocked" -> LineTone.Danger; else -> LineTone.Good }
        val resetsAt = b.num("resets_at")?.toLong()
        val span = resetsAt?.let { at -> SettingsWords.span(w, (at - now.epochSecond) / SECONDS_PER_HOUR) }
        val stand = when (tone) {
            LineTone.Good -> if (span == null) w.s(R.string.spend_stand_ok) else w.s(R.string.spend_stand_ok_resets, span)
            LineTone.Warn -> if (span == null) w.s(R.string.spend_stand_warn) else w.s(R.string.spend_stand_warn_resets, span)
            LineTone.Danger -> if (span == null) w.s(R.string.spend_stand_exceeded) else w.s(R.string.spend_stand_exceeded_resets, span)
        }
        return DailyLimit(
            title = w.s(R.string.usage_sheet_limit_day, UsageWords.usd(limit)),
            used = w.s(R.string.usage_sheet_used, UsageWords.usd(spent)),
            fraction = (pct / PERCENT).coerceIn(0.0, 1.0).toFloat(),
            meter = w.s(R.string.usage_sheet_meter, pct.roundToInt().toString()),
            tone = tone,
            stand = stand,
            reset = resetsAt?.takeIf { it % SECONDS_PER_DAY == 0L }?.let { at -> resetWords(w, Instant.ofEpochSecond(at), zone) },
        )
    }

    /** "Limits reset at midnight UTC, which is 3:00 AM in Kampala."; where the owner is on UTC itself, or the zone names no city, only the first half. */
    fun resetWords(w: Words, midnight: Instant, zone: ZoneId): String {
        val city = city(zone)
        if (city == null || zone.rules.getOffset(midnight).totalSeconds == 0) return w.s(R.string.usage_sheet_reset_utc_only)
        return w.s(R.string.usage_sheet_reset_utc, w.clock(midnight, zone), city)
    }

    /** What the More menu says beside "Spending": the amount left on the service, as the sheet says it. Null when HQ has none to say. */
    fun menuHint(w: Words, d: UsageDetail?): String? = d?.left?.let { w.s(R.string.more_spending_left, it) }
}
