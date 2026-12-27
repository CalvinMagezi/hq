package example.hq.spike

import android.app.AlarmManager
import android.appwidget.AppWidgetManager
import android.content.Context
import android.widget.FrameLayout
import android.widget.TextView
import androidx.test.core.app.ApplicationProvider
import example.hq.spike.capture.NeedsYouWidget
import example.hq.spike.capture.Widgets
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class NeedsWidgetTest {
    private val c: Context = ApplicationProvider.getApplicationContext()
    private val prefs get() = c.getSharedPreferences("widgets", Context.MODE_PRIVATE)

    @Before fun fresh() {
        prefs.edit().clear().commit()
    }

    private fun words(widthDp: Int = 0, heightDp: Int = 0): String {
        val view = Widgets.needsView(c, widthDp, heightDp).apply(c, FrameLayout(c))
        return view.findViewById<TextView>(R.id.needs_hint).text.toString()
    }

    @Test fun oldQuietIsNotToldAsQuietNow() {
        Widgets.needs(c, 0, null)
        assertEquals("Nothing needs you right now.", words())
        assertEquals("All clear", words(110, 110))
        prefs.edit().putLong("checked_ms", System.currentTimeMillis() - 3_600_000).commit()
        assertEquals("Nothing needed you when HQ last answered.", words())
        assertEquals("No news", words(110, 110))
    }

    @Test fun onlyASmallWidgetIsSmall() {
        assertFalse(Widgets.needsIsSmall(0, 0, 1f))
        assertFalse(Widgets.needsIsSmall(180, 200, 1f))
        assertTrue(Widgets.needsIsSmall(110, 200, 1f))
        assertTrue(Widgets.needsIsSmall(180, 110, 1f))
        assertTrue("large text needs more height", Widgets.needsIsSmall(180, 200, 1.6f))
    }

    @Test fun aWidgetOnTheHomeScreenIsDrawnAgainOnceItWouldBeOld() {
        val alarms = shadowOf(c.getSystemService(AlarmManager::class.java))
        Widgets.needs(c, 0, null)
        assertTrue("no widget, nothing to wake for", alarms.scheduledAlarms.isEmpty())
        shadowOf(AppWidgetManager.getInstance(c)).createWidget(NeedsYouWidget::class.java, R.layout.widget_needs)
        prefs.edit().clear().commit()
        Widgets.needs(c, 0, null)
        val alarm = alarms.scheduledAlarms.single()
        assertEquals("it never wakes the phone", AlarmManager.ELAPSED_REALTIME, alarm.type)
    }
}
