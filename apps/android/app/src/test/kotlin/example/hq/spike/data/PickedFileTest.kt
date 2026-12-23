package example.hq.spike.data

import android.content.ContentProvider
import android.content.ContentValues
import android.database.Cursor
import android.database.MatrixCursor
import android.net.Uri
import android.provider.OpenableColumns
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class PickedFileTest {
    private val resolver = ApplicationProvider.getApplicationContext<android.app.Application>().contentResolver

    private fun ask(authority: String) = runBlocking { resolver.describeFile(Uri.parse("content://$authority/scan.pdf")) }

    @Test fun theNameSizeAndKindComeFromTheAppThatHoldsTheFile() {
        Robolectric.buildContentProvider(Answers::class.java).create("com.example.answers")
        val file = ask("com.example.answers")
        assertEquals(Triple("Invoice.pdf", 12L, "application/pdf"), Triple(file.name, file.size, file.mime))
    }

    @Test fun anAppThatRefusesLeavesTheEndOfTheAddressAsTheName() {
        Robolectric.buildContentProvider(Refuses::class.java).create("com.example.refuses")
        val file = ask("com.example.refuses")
        assertEquals("scan.pdf" to -1L, file.name to file.size)
    }

    open class Answers : ContentProvider() {
        override fun onCreate() = true
        override fun getType(uri: Uri): String? = "application/pdf"
        override fun query(uri: Uri, projection: Array<out String>?, selection: String?, selectionArgs: Array<out String>?, sortOrder: String?): Cursor? =
            MatrixCursor(arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE)).apply { addRow(arrayOf<Any>("Invoice.pdf", 12L)) }
        override fun insert(uri: Uri, values: ContentValues?): Uri? = null
        override fun delete(uri: Uri, selection: String?, selectionArgs: Array<out String>?) = 0
        override fun update(uri: Uri, values: ContentValues?, selection: String?, selectionArgs: Array<out String>?) = 0
    }

    class Refuses : Answers() {
        override fun getType(uri: Uri): String? = throw SecurityException("no")
        override fun query(uri: Uri, projection: Array<out String>?, selection: String?, selectionArgs: Array<out String>?, sortOrder: String?): Cursor? = throw SecurityException("no")
    }
}
