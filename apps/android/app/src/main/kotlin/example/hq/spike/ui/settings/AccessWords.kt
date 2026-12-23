package example.hq.spike.ui.settings

import androidx.annotation.StringRes
import example.hq.spike.R
import example.hq.spike.data.SandboxGrant
import example.hq.spike.data.SandboxSummaryResponse
import example.hq.spike.ui.inbox.SandboxGrantWords
import example.hq.spike.ui.shell.Words
import java.time.Instant

/**
 * What the Access page has read from HQ: the week's counts, the standing rules, and the grants of every helper. A list is null until HQ
 * has given it, so the page never says "none" about a permission that may be in place.
 */
data class AccessData(
    val summary: SandboxSummaryResponse? = null,
    val rules: List<SandboxGrant>? = null,
    val grants: List<SandboxGrant>? = null,
    val loaded: Boolean = false,
    /** The last look got no answer for the rules or for the grants. */
    val failed: Boolean = false,
)

/** What the learned-rules list has read: never "none" until HQ has said so. */
sealed interface LearnedRulesState {
    data object Loading : LearnedRulesState
    /** The read failed (or came back unreadable). The rules may exist, so the page says it does not know. */
    data object Failed : LearnedRulesState
    data class Loaded(val rules: List<example.hq.spike.data.LearnedRule>) : LearnedRulesState
}

/** One of the three numbers at the top of Access. */
data class AccessTile(@StringRes val label: Int, val value: Int)

/** The words and counts of the Access page, built from the same answers as the weekly summary line. Pure. */
object AccessWords {
    /** The tiles say "In the last 7 days": the window the summary is asked for. */
    const val DAYS = 7

    /**
     * Allowed for you, Asked you, Refused: the numbers of `grants_settings_summary`, not a second query. Null while HQ has not answered,
     * so the tiles stay out rather than read zero.
     */
    fun tiles(summary: SandboxSummaryResponse?): List<AccessTile>? = summary?.summary?.let {
        listOf(
            AccessTile(R.string.grants_tile_allowed, it.approvedByPolicy),
            AccessTile(R.string.grants_tile_asked, it.askedOwner),
            AccessTile(R.string.grants_tile_refused, it.refused),
        )
    }

    /** What is allowed at this moment, for one helper at a time: live resource grants that are not standing rules. */
    fun allowedNow(grants: List<SandboxGrant>): List<SandboxGrant> = grants.filter { it.isResource && it.isActive && !it.isStandingRule }

    /** What was decided before and no longer holds (revoked, expired, refused, declined), newest first. A request still waiting is not history. */
    fun history(grants: List<SandboxGrant>): List<SandboxGrant> =
        grants.filter { it.isResource && !it.isStandingRule && !it.isPending && !it.isActive }.sortedByDescending { it.decidedAt ?: it.requestedAt }

    /** Standing rules that still apply, in the order HQ gave them. */
    fun liveRules(rules: List<SandboxGrant>): List<SandboxGrant> = rules.filter { it.isResource && it.isActive }

    private const val MILLIS_FROM = 100_000_000_000L

    /** HQ stamps a grant in seconds or in milliseconds; both read as a moment. */
    fun moment(stamp: Long?): Instant? = stamp?.takeIf { it > 0 }?.let { if (it >= MILLIS_FROM) Instant.ofEpochMilli(it) else Instant.ofEpochSecond(it) }

    /** "just now", "5 min ago", "3 h ago", "yesterday", "4 d ago"; empty when HQ gave no time. */
    fun ago(w: Words, stamp: Long?, now: Instant): String {
        val then = moment(stamp) ?: return ""
        val minutes = java.time.Duration.between(then, now).toMinutes().coerceAtLeast(0)
        return when {
            minutes < 1 -> w.s(R.string.age_just_now)
            minutes < 60 -> w.s(R.string.settings_ago_min, minutes)
            minutes < 24 * 60 -> w.s(R.string.age_hours, minutes / 60)
            minutes < 48 * 60 -> w.s(R.string.time_yesterday)
            else -> w.s(R.string.age_days, minutes / (24 * 60))
        }
    }

    /** The stamp a row's age counts from: when it was decided, else when it was asked. */
    fun decidedOrAsked(g: SandboxGrant): Long = g.decidedAt ?: g.requestedAt

    /** "Write access · by you · 5 min ago": what a live grant allows, who allowed it, and when. */
    fun grantLine(w: Words, g: SandboxGrant, now: Instant): String =
        listOf(w.s(SandboxGrantWords.modeRes(g.capability)), w.s(if (g.decidedBy == "policy") R.string.grants_by_policy else R.string.grants_by_owner), ago(w, decidedOrAsked(g), now))
            .filter { it.isNotBlank() }.joinToString(" · ")

    /** "Allowed once and for all · 3 d ago": the line under a standing rule. */
    fun ruleLine(w: Words, rule: SandboxGrant, now: Instant): String {
        val age = ago(w, decidedOrAsked(rule), now)
        return if (age.isBlank()) w.s(R.string.grants_rule_line_undated) else w.s(R.string.grants_rule_line, age)
    }

    /** "Revoked · 2 d ago": a line of History. */
    fun historyLine(w: Words, g: SandboxGrant, now: Instant): String =
        listOf(w.s(SandboxGrantWords.stateRes(g.state)), ago(w, decidedOrAsked(g), now)).filter { it.isNotBlank() }.joinToString(" · ")

    /** "Made Tue 3 Nov · Last used 12:40 · Lapses Thu 3 Dec if unused": the line under a learned rule. A moment HQ did not give is left out. */
    fun learnedRuleLine(w: Words, rule: example.hq.spike.data.LearnedRule, now: Instant = Instant.now()): String {
        fun day(stamp: Long?) = moment(stamp)?.let { w.clockOrDay(it, now) }
        return listOfNotNull(
            day(rule.createdAt)?.let { w.s(R.string.rules_learned_made, it) },
            day(rule.lastUsedAt)?.let { w.s(R.string.rules_learned_used, it) } ?: w.s(R.string.rules_learned_unused),
            day(rule.expiresAt)?.let { w.s(R.string.rules_learned_ends, it) },
        ).joinToString(" · ")
    }
}
