package example.hq.spike.ui.chat.blocks

import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.dp
import example.hq.spike.data.SheetCell
import example.hq.spike.data.SheetView
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** A sheet and a chart are read by their positions: a number beside its own name, a heading over its column, no words on top of each other. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w360dp-h760dp-xhdpi")
class GridAndPlotTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private fun word(text: String) = SheetCell(text, formula = false, number = false, error = false)
    private fun number(text: String) = SheetCell(text, formula = false, number = true, error = false)
    private fun at(text: String): DpRect = rule.onNodeWithText(text, useUnmergedTree = true).getUnclippedBoundsInRoot()
    private fun middle(r: DpRect) = (r.top.value + r.bottom.value) / 2

    @Test fun aNameOnTwoLinesKeepsItsNumberBesideItAndHeadingsSitOverNumbers() {
        val rows = listOf(
            listOf(word("Item"), word("Qty")),
            listOf(word("Sugar, brown, in 50 kg sacks"), number("12")),
            listOf(word("Salt"), number("900,000")),
        )
        rule.setContent { HqTheme { SheetGrid(SheetView("Stock", rows, 0, 0, 3, 2, "Stock"), editable = false) { _, _, _ -> } } }
        assertEquals(middle(at("Sugar, brown, in 50 kg sacks")), middle(at("12")), 0.6f)
        assertEquals(middle(at("Salt")), middle(at("900,000")), 0.6f)
        assertEquals(at("900,000").right.value, at("Qty").right.value, 0.6f)
    }

    @Test fun aColumnIsNumbersWhenEveryFilledCellIsOne() {
        assertTrue(isNumberColumn(listOf(number("1"), word(""), number("2"))))
        assertFalse(isNumberColumn(listOf(number("1"), word("n/a"))))
        assertFalse(isNumberColumn(listOf(word(""), word(""))))
    }

    private fun spec(json: String) = (Charts.parse(json) as ChartParse.Ok).spec

    @Test fun theAxisTitleStaysClearOfTheNumbersAndLongLabelsAreSkipped() {
        lateinit var tm: TextMeasurer
        for (scale in listOf(1f, 1.6f)) {
            val density = Density(2f, scale)
            if (scale == 1f) rule.setContent { CompositionLocalProvider(LocalDensity provides density) { tm = rememberTextMeasurer() } }
            rule.waitForIdle()
            val months = spec("""{"type":"line","labels":["January","February","March","April","May","June","July","August"],"series":[{"name":"t","values":[1500000,2,3,4,5,6,7,8]}],"yLabel":"total"}""")
            val y = Charts.yScale(Charts.yValuesOf(months))
            with(density) {
                val plot = plotOf(months, y, tm, 600f, 420f)
                val style = androidx.compose.ui.text.TextStyle(fontSize = androidx.compose.ui.unit.TextUnit(12f, androidx.compose.ui.unit.TextUnitType.Sp))
                val number = y.ticks.maxOf { tm.measure(Charts.compact(it), style, density = density).size.width }
                val title = tm.measure("total", style, density = density).size.height
                assertTrue("$scale: ${plot.left}", plot.left - 6.dp.toPx() - number >= plot.yLabelAt + title / 2f - 1f)
                assertTrue("$scale: every ${plot.every}", plot.every >= 2)
                assertTrue(plot.right < 600f - 12.dp.toPx())
            }
        }
    }
}
