package example.hq.spike

import android.content.Context
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** A sentence with a blank in it must survive being filled: one bare percent sign beside a blank throws when it is shown. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class StringsFillTest {
    private val c: Context = ApplicationProvider.getApplicationContext()

    @Test fun everySentenceWithABlankCanBeFilled() {
        val blank = Regex("%(\\d+\\$)?[sd]")
        val blanks = Array<Any>(12) { "1" }
        val broken = R.string::class.java.fields.filter { field ->
            val id = field.getInt(null)
            val text = c.getString(id)
            blank.containsMatchIn(text) && !text.contains("%d") && runCatching { c.getString(id, *blanks) }.isFailure
        }.map { it.name }
        assertEquals(emptyList<String>(), broken)
    }
}
