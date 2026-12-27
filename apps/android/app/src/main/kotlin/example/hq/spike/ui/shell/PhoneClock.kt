package example.hq.spike.ui.shell

import android.content.Context
import android.text.format.DateFormat
import java.time.LocalTime
import java.time.format.DateTimeFormatter

/**
 * The one way a time of day is written where no [android.content.Context] is at hand: in the phone's own 12 or 24-hour
 * setting, as [Words.clock] writes it. Read again each time the app comes to the front, since the setting can change.
 */
object PhoneClock {
    @Volatile var is24Hour: Boolean = true

    fun read(context: Context) {
        is24Hour = DateFormat.is24HourFormat(context)
    }

    fun time(at: LocalTime): String = at.format(DateTimeFormatter.ofPattern(if (is24Hour) "HH:mm" else "h:mm a"))
}
