package example.hq.spike.ui.settings

import example.hq.spike.ui.settings.PinSteps.Mode
import example.hq.spike.ui.settings.PinSteps.Next
import example.hq.spike.ui.settings.PinSteps.Step
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class PinStepsTest {
    @Test fun settingAsksTwiceThenSends() {
        val first = PinSteps.start(Mode.Set)
        assertEquals(Step.New, first.step)
        val again = (PinSteps.typed(first, "2580") as Next.Ask).flow
        assertEquals(Step.Repeat, again.step)
        assertEquals(Next.Send(Mode.Set, "", "2580"), PinSteps.typed(again, "2580"))
    }

    @Test fun twoDifferentPinsStartTheNewPinAgain() {
        val again = (PinSteps.typed(PinSteps.start(Mode.Set), "2580") as Next.Ask).flow
        val differ = PinSteps.typed(again, "1111") as Next.Differ
        assertEquals(Step.New, differ.flow.step)
        assertEquals("", differ.flow.pin)
    }

    @Test fun aShortPinIsRefusedBeforeTheRepeat() {
        assertTrue(PinSteps.typed(PinSteps.start(Mode.Set), "12") is Next.TooShort)
    }

    @Test fun changingAsksForTheCurrentPinFirstAndRemovingAsksOnlyForIt() {
        val change = PinSteps.start(Mode.Change)
        assertEquals(Step.Current, change.step)
        val next = (PinSteps.typed(change, "2580") as Next.Ask).flow
        assertEquals(Step.New, next.step)
        assertEquals("2580", next.current)
        assertEquals(Next.Send(Mode.Remove, "2580", ""), PinSteps.typed(PinSteps.start(Mode.Remove), "2580"))
    }
}
