package example.hq.spike.engine

import org.junit.Assert.assertEquals
import org.junit.Test

class EngineLogicTest {
    private val facts = EngineLogic.Facts(engineCode = 12, appCode = 9, minApp = 9, setAside = 0, cannotRun = 0, withdrawn = emptySet())

    @Test fun aNewerEngineThatFitsTheAppIsUsed() {
        assertEquals(EngineStatus.InUse(12), EngineLogic.status(facts))
    }

    @Test fun theAppsOwnCopyRunsWheneverTheEngineDoesNotFit() {
        val unfit = listOf(
            facts.copy(engineCode = null),
            facts.copy(minApp = null),
            facts.copy(appCode = 12),
            facts.copy(appCode = 13),
            facts.copy(minApp = 10),
            facts.copy(withdrawn = setOf(12L)),
        )
        for (f in unfit) assertEquals(f.toString(), EngineStatus.None, EngineLogic.status(f))
    }

    @Test fun aSetAsideOrDeadEngineStaysOffUntilANewerOne() {
        assertEquals(EngineStatus.SetAside(12), EngineLogic.status(facts.copy(setAside = 12)))
        assertEquals(EngineStatus.CannotRun(12), EngineLogic.status(facts.copy(cannotRun = 12)))
        assertEquals(EngineStatus.InUse(13), EngineLogic.status(facts.copy(engineCode = 13, setAside = 12, cannotRun = 11)))
    }

    @Test fun threeShortRunsInARowGiveUpAndOneLongRunForgives() {
        var runs = 0
        repeat(EngineLogic.SHORT_RUNS - 1) { runs = EngineLogic.shortRuns(runs, 1_000) }
        assertEquals(EngineLogic.SHORT_RUNS - 1, runs)
        assertEquals(0, EngineLogic.shortRuns(runs, EngineLogic.SHORT_RUN_MS))
        assertEquals(EngineLogic.SHORT_RUNS, EngineLogic.shortRuns(runs, 0))
    }
}
