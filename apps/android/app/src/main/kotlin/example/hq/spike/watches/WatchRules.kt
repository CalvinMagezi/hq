package example.hq.spike.watches

import org.json.JSONArray
import org.json.JSONObject

/** Something only this phone can see. The rule comes from HQ; the matching happens here (docs/WATCHERS.md). */
sealed interface PhoneRule {
    data class Sms(val from: String?, val contains: String?, val minAmount: Long?) : PhoneRule
    data class App(val app: String, val from: String?, val contains: String?) : PhoneRule
    data class Battery(val on: BatteryOn, val level: Int) : PhoneRule
}

enum class BatteryOn { Low, Unplugged, Plugged }

/**
 * One phone watch as HQ lists it. [key] names it on this phone ([SERVER_PREFIX] marks the server HQ's), [spec] is the rule's own
 * JSON, which a tap on Turn on is bound to: a rule that changes after the tap is not the rule the owner turned on.
 */
data class PhoneWatch(
    val key: String,
    val title: String,
    val waitingFor: String,
    val status: String,
    val repeats: Boolean,
    val rule: PhoneRule,
    val spec: String,
) {
    /** Whether it reads messages, so it waits for a tap on this phone. */
    val readsMessages: Boolean get() = rule is PhoneRule.Sms || rule is PhoneRule.App
}

/** What the charger and battery said last time, so each change is told once. */
data class BatteryMemory(val plugged: Boolean? = null, val toldLow: Boolean = false)

/** The pure part: reading HQ's list and deciding what matches. No Android types, so tests run on the JVM. */
object WatchRules {
    const val SERVER_PREFIX = "server:"
    const val WAITING = "waiting_phone"
    const val WATCHING = "watching"
    private const val DEFAULT_LOW = 20
    /** A low battery is told again only after it rose this far past the line. */
    private const val LOW_SLACK = 5
    /** A number with this many digits is a phone number, compared by its last [PHONE_TAIL] digits (0712… and +256712… are one). */
    private const val PHONE_DIGITS = 9
    private const val PHONE_TAIL = 9

    fun isList(body: String): Boolean = runCatching { JSONObject(body).optJSONArray("watches") }.getOrNull() != null

    fun parse(body: String, server: Boolean): List<PhoneWatch> {
        val rows = runCatching { JSONObject(body).optJSONArray("watches") }.getOrNull() ?: JSONArray()
        return (0 until rows.length()).mapNotNull { rows.optJSONObject(it)?.let { row -> watch(row, server) } }
    }

    private fun watch(row: JSONObject, server: Boolean): PhoneWatch? {
        val id = row.optString("id").ifEmpty { return null }
        val status = row.optString("status")
        if (status != WAITING && status != WATCHING) return null
        val spec = row.optJSONObject("spec") ?: return null
        val rule = rule(spec) ?: return null
        return PhoneWatch(
            key = if (server) SERVER_PREFIX + id else id,
            title = row.optString("title"),
            waitingFor = row.optString("waiting_for"),
            status = status,
            repeats = row.optBoolean("repeats"),
            rule = rule,
            spec = canonical(spec),
        )
    }

    /** The same rule gives the same text whatever order its fields came in. */
    private fun canonical(spec: JSONObject): String = spec.keys().asSequence().sorted().joinToString("\n") { "$it=${spec.opt(it)}" }

    private fun rule(spec: JSONObject): PhoneRule? {
        fun text(name: String): String? = if (spec.isNull(name)) null else spec.optString(name).trim().ifEmpty { null }
        return when (spec.optString("kind")) {
            "sms" -> {
                val rule = PhoneRule.Sms(text("from"), text("contains"), spec.optLong("min_amount").takeIf { it > 0 })
                // A rule that names nothing would match every message: it is refused here as HQ refuses it.
                rule.takeIf { it.from != null || it.contains != null || it.minAmount != null }
            }
            "notification" -> text("app")?.let { PhoneRule.App(it, text("from"), text("contains")) }
            "battery" -> {
                val on = when (spec.optString("when", "low")) {
                    "low" -> BatteryOn.Low
                    "unplugged" -> BatteryOn.Unplugged
                    "plugged" -> BatteryOn.Plugged
                    else -> return null
                }
                PhoneRule.Battery(on, spec.optInt("level", DEFAULT_LOW).coerceIn(1, 99))
            }
            else -> null
        }
    }

    private fun squeeze(s: String): String = s.lowercase().filterNot { it.isWhitespace() }

    private fun spaced(s: String): String = s.lowercase().split(Regex("\\s+")).filter { it.isNotEmpty() }.joinToString(" ")

    private fun has(text: String, part: String): Boolean = spaced(part) in spaced(text)

    private fun isNumber(s: String): Boolean = s.any { it.isDigit() } && s.all { it.isDigit() || it in "+-() " }

    /** [sender] is the address the message came from; [name] is that number's contact name, when the phone has one. */
    fun senderMatches(from: String, sender: String, name: String?): Boolean {
        if (isNumber(from)) {
            val want = from.filter { it.isDigit() }
            val got = sender.filter { it.isDigit() }
            if (!isNumber(sender)) return false
            return if (want.length >= PHONE_DIGITS && got.length >= PHONE_DIGITS) want.takeLast(PHONE_TAIL) == got.takeLast(PHONE_TAIL) else want == got
        }
        val want = squeeze(from)
        return want in squeeze(sender) || (name != null && want in squeeze(name))
    }

    fun smsMatches(rule: PhoneRule.Sms, sender: String, name: String?, body: String): Boolean =
        (rule.from == null || senderMatches(rule.from, sender, name)) &&
            (rule.contains == null || has(body, rule.contains)) &&
            (rule.minAmount == null || amounts(body).any { it >= rule.minAmount })

    fun appNamed(rule: PhoneRule.App, pkg: String, label: String?): Boolean {
        val want = squeeze(rule.app)
        return want.isNotEmpty() && (want in squeeze(pkg) || (label != null && want in squeeze(label)))
    }

    fun appMatches(rule: PhoneRule.App, pkg: String, label: String?, title: String?, text: String?): Boolean =
        appNamed(rule, pkg, label) &&
            (rule.from == null || (title != null && has(title, rule.from))) &&
            (rule.contains == null || has("${title.orEmpty()} ${text.orEmpty()}", rule.contains))

    private const val NUMBER = "([0-9]{1,3}(?:,[0-9]{3})+|[0-9]+)(?:\\.[0-9]+)?"
    private const val CURRENCY = "UGX|USh|Ushs|Shs|KES|Ksh|TZS|RWF|USD|EUR|GBP|NGN"
    private val AMOUNT_AFTER_CURRENCY = Regex("(?:(?<![A-Za-z])(?:$CURRENCY)\\.?|[$€£])\\s?$NUMBER", RegexOption.IGNORE_CASE)
    private val AMOUNT_BEFORE_CURRENCY = Regex("(?<![0-9,.])$NUMBER\\s?(?:(?:$CURRENCY)(?![A-Za-z])|/=|/-)", RegexOption.IGNORE_CASE)
    /** A balance or a fee is money in the message, not money that moved: "tell me when 100,000 arrives" must not ring for either. */
    private val NOT_MOVED = Regex("(bal(ance)?|fees?|charges?|tax|levy)\\.?\\s*(is|of)?\\s*[:=]?\\s*$", RegexOption.IGNORE_CASE)
    private const val BEFORE = 24
    private val TRAILING_CURRENCY = Regex("(?:$CURRENCY|[$€£])\\.?\\s*$", RegexOption.IGNORE_CASE)

    /** The sums of money a message names, leaving out balances and fees. */
    fun amounts(text: String): List<Long> {
        val found = AMOUNT_AFTER_CURRENCY.findAll(text) + AMOUNT_BEFORE_CURRENCY.findAll(text)
        return found.mapNotNull { m ->
            val before = text.substring(maxOf(0, m.range.first - BEFORE), m.range.first).replace(TRAILING_CURRENCY, "")
            if (NOT_MOVED.containsMatchIn(before)) null else m.groupValues[1].replace(",", "").toLongOrNull()
        }.distinct().toList()
    }

    /**
     * Whether a battery watch fires for this reading, and what to remember. A low battery is told once until it recovers; the
     * charger watches tell of a change, so the first reading only remembers.
     */
    fun battery(rule: PhoneRule.Battery, percent: Int, plugged: Boolean, memory: BatteryMemory): Pair<Boolean, BatteryMemory> = when (rule.on) {
        BatteryOn.Low -> when {
            !plugged && percent <= rule.level && !memory.toldLow -> true to BatteryMemory(plugged, true)
            memory.toldLow && (plugged || percent > rule.level + LOW_SLACK) -> false to BatteryMemory(plugged, false)
            else -> false to memory.copy(plugged = plugged)
        }
        BatteryOn.Unplugged -> (memory.plugged == true && !plugged) to memory.copy(plugged = plugged)
        BatteryOn.Plugged -> (memory.plugged == false && plugged) to memory.copy(plugged = plugged)
    }
}
