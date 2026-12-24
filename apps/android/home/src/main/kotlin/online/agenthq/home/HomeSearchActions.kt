package online.agenthq.home

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.AlarmClock
import android.provider.Settings
import java.math.BigDecimal
import java.math.MathContext

/*
 * Things search can do with what was typed, without knowing any app: work out a sum, put a number or a
 * mobile-money code in the dialler, start a timer, or open one of the phone's settings screens. All of it
 * is worked out on the phone and nothing happens until a row is tapped.
 */

internal sealed interface QuickAction {
    data class Sum(val result: String) : QuickAction
    data class Dial(val number: String) : QuickAction
    data class Timer(val seconds: Int) : QuickAction
}

private const val MAX_INPUT = 64
private const val MAX_TIMER_SECONDS = 24 * 60 * 60
private const val SCREEN_MIN_LENGTH = 3
private const val SCREEN_LIMIT = 3
private val Ussd = Regex("""\*[0-9*#]*#""")
private val PhoneNumber = Regex("""[+0][0-9 ()\-]{5,20}""")
private val PHONE_DIGITS = 7..15
private val TimerWords = Regex("""(?:timer (\d{1,5}) ?([a-z]*))|(?:(\d{1,5}) ?([a-z]*) timer)""")
private val Spaces = Regex("""\s+""")

/** What the whole query asks for, or null when it is only words to search for. */
internal fun quickAction(query: String): QuickAction? {
    val text = query.trim()
    if (text.isEmpty() || text.length > MAX_INPUT) return null
    dialled(text)?.let { return QuickAction.Dial(it) }
    timerSeconds(text)?.let { return QuickAction.Timer(it) }
    return Sum.of(text)?.let { QuickAction.Sum(it) }
}

private fun dialled(text: String): String? {
    if (Ussd.matches(text)) return text
    return text.takeIf { PhoneNumber.matches(it) && it.count(Char::isDigit) in PHONE_DIGITS }
}

private fun timerSeconds(text: String): Int? {
    val match = TimerWords.matchEntire(text.lowercase().replace(Spaces, " ")) ?: return null
    val (first, firstUnit, second, secondUnit) = match.destructured
    val count = first.ifEmpty { second }.toIntOrNull() ?: return null
    val unit = when (firstUnit.ifEmpty { secondUnit }) {
        "s", "sec", "secs", "second", "seconds" -> 1
        "", "m", "min", "mins", "minute", "minutes" -> 60
        "h", "hr", "hrs", "hour", "hours" -> 60 * 60
        else -> return null
    }
    return (count.toLong() * unit).takeIf { it in 1..MAX_TIMER_SECONDS.toLong() }?.toInt()
}

/**
 * A small calculator: + - x / and brackets. A percentage added or taken off is of what came before, as on a
 * phone's calculator, so 1000+18% is 1180. A lone number is not a sum.
 */
internal class Sum private constructor(private val text: String) {
    private var at = 0
    private var operators = 0

    private class Value(val amount: BigDecimal, val percent: Boolean = false)

    private fun peek(): Char? {
        while (at < text.length && text[at] == ' ') at++
        return text.getOrNull(at)
    }

    private fun take(allowed: String): Char? = peek()?.takeIf { it in allowed }?.also { at++ }

    private fun expression(): BigDecimal? {
        var total = term()?.amount ?: return null
        while (true) {
            val sign = take("+-−") ?: return total
            operators++
            val next = term() ?: return null
            val amount = if (next.percent) total.multiply(next.amount, MathContext.DECIMAL64) else next.amount
            total = if (sign == '+') total.add(amount, MathContext.DECIMAL64) else total.subtract(amount, MathContext.DECIMAL64)
        }
    }

    /** A term that is nothing but a percentage keeps the mark, for [expression] to take it of the total. */
    private fun term(): Value? {
        var value = factor() ?: return null
        while (true) {
            val sign = take("*x×/÷") ?: return value
            operators++
            val next = factor() ?: return null
            val divide = sign == '/' || sign == '÷'
            if (divide && next.amount.signum() == 0) return null
            val amount = if (divide) value.amount.divide(next.amount, MathContext.DECIMAL64)
            else value.amount.multiply(next.amount, MathContext.DECIMAL64)
            value = Value(amount)
        }
    }

    private fun factor(): Value? {
        val negative = take("-−") != null
        val amount = if (take("(") != null) {
            val inner = expression() ?: return null
            if (take(")") == null) return null
            inner
        } else {
            number() ?: return null
        }
        val signed = if (negative) amount.negate() else amount
        return if (take("%") != null) Value(signed.movePointLeft(2), percent = true) else Value(signed)
    }

    /** Digits, with commas only between thousands, as money is written here. */
    private fun number(): BigDecimal? {
        peek()
        val match = Number.matchAt(text, at) ?: return null
        at = match.range.last + 1
        if (text.getOrNull(at)?.let { it == ',' || it == '.' || it.isDigit() } == true) return null
        return match.value.replace(",", "").toBigDecimalOrNull()
    }

    companion object {
        private val Number = Regex("""\d{1,3}(?:,\d{3})+(?:\.\d+)?|\d+(?:\.\d+)?|\.\d+""")
        private val Limit = BigDecimal("1e15")
        private const val DECIMALS = 6

        fun of(text: String): String? {
            val sum = Sum(text)
            val result = sum.expression() ?: return null
            if (sum.peek() != null || sum.operators == 0 || result.abs() >= Limit) return null
            return format(result)
        }

        private fun format(value: BigDecimal): String {
            val rounded = value.setScale(DECIMALS, java.math.RoundingMode.HALF_UP).stripTrailingZeros()
            if (rounded.signum() == 0) return "0"
            val plain = rounded.abs().toPlainString()
            val whole = plain.substringBefore('.').reversed().chunked(3).joinToString(",").reversed()
            val rest = if ('.' in plain) "." + plain.substringAfter('.') else ""
            return (if (rounded.signum() < 0) "-" else "") + whole + rest
        }
    }
}

/** A settings screen Android offers every app, and the words that find it. */
internal enum class SystemScreen(val label: Int, val action: String, vararg val words: String) {
    Wifi(R.string.setting_wifi, Settings.ACTION_WIFI_SETTINGS, "wifi", "wi-fi", "wireless"),
    Bluetooth(R.string.setting_bluetooth, Settings.ACTION_BLUETOOTH_SETTINGS, "bluetooth"),
    Network(R.string.setting_network, Settings.ACTION_WIRELESS_SETTINGS, "network", "hotspot", "tethering", "connections"),
    Data(
        R.string.setting_data,
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) Settings.ACTION_DATA_USAGE_SETTINGS
        else Settings.ACTION_WIRELESS_SETTINGS,
        "data usage", "mobile data", "data bundle",
    ),
    Airplane(R.string.setting_airplane, Settings.ACTION_AIRPLANE_MODE_SETTINGS, "airplane", "flight mode"),
    Battery(R.string.setting_battery, Intent.ACTION_POWER_USAGE_SUMMARY, "battery", "power"),
    Display(R.string.setting_display, Settings.ACTION_DISPLAY_SETTINGS, "display", "brightness", "screen timeout", "dark mode"),
    Sound(R.string.setting_sound, Settings.ACTION_SOUND_SETTINGS, "sound", "volume", "ringtone", "vibration"),
    Storage(R.string.setting_storage, Settings.ACTION_INTERNAL_STORAGE_SETTINGS, "storage", "space"),
    Apps(R.string.setting_apps, Settings.ACTION_APPLICATION_SETTINGS, "apps", "uninstall"),
    Location(R.string.setting_location, Settings.ACTION_LOCATION_SOURCE_SETTINGS, "location", "gps"),
    Keyboard(R.string.setting_keyboard, Settings.ACTION_INPUT_METHOD_SETTINGS, "keyboard"),
    All(R.string.setting_all, Settings.ACTION_SETTINGS, "settings"),
}

/** The screens a query starts to name. */
internal fun systemScreens(query: String): List<SystemScreen> {
    val needle = query.trim().lowercase()
    if (needle.length < SCREEN_MIN_LENGTH) return emptyList()
    return SystemScreen.entries.filter { screen -> screen.words.any { it.startsWith(needle) } }.take(SCREEN_LIMIT)
}

internal fun Context.openScreen(screen: SystemScreen): Boolean = start(Intent(screen.action))

/** Opens the dialler with the number in it. The owner still presses call. */
internal fun Context.dial(number: String): Boolean = start(Intent(Intent.ACTION_DIAL, Uri.fromParts("tel", number, null)))

/** Hands the length to the clock app, which shows the timer. */
internal fun Context.startTimer(seconds: Int): Boolean = start(
    Intent(AlarmClock.ACTION_SET_TIMER).putExtra(AlarmClock.EXTRA_LENGTH, seconds).putExtra(AlarmClock.EXTRA_SKIP_UI, false),
)

internal fun Context.copySum(result: String): Boolean = runCatching {
    getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText(null, result))
    // From Android 13 the system says it was copied.
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) showMessage(R.string.search_sum_copied)
}.isSuccess

internal fun Context.timerLength(seconds: Int): String = when {
    seconds % 3600 == 0 -> getString(R.string.timer_hours, seconds / 3600)
    seconds % 60 == 0 -> getString(R.string.timer_minutes, seconds / 60)
    else -> getString(R.string.timer_seconds, seconds)
}

private fun Context.start(intent: Intent): Boolean =
    runCatching { startActivity(intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }.isSuccess
