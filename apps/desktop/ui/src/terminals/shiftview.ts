// The Shift report over the stage: asked for from the clock, or offered on coming back.
import type { Backend } from './api'
import { AWAY_SINCE_KEY, drawShift, isEmptyShift, parseDeskSpend, parseShift, readTimestamp, reportIds, shiftSince, type AwayWatch, type ShiftHandlers, type ShiftViewState } from './shift'

export interface ShiftDeps {
  /** Puts the report's panel over the stage. */
  bringUp(): Promise<void>
  /** Called as HQ is asked; the answer says, once HQ has replied, whether the person is still free to be shown a
   * report they did not ask for. */
  watchPerson(): () => boolean
  stopped(): boolean
  handlers: ShiftHandlers
}

export class ShiftPanel {
  private seq = 0
  private state: ShiftViewState | undefined

  constructor(
    private readonly el: HTMLElement,
    private readonly backend: Backend,
    private readonly away: AwayWatch,
    private readonly deps: ShiftDeps,
  ) {}

  /** Opens the report at once and fills it when HQ answers with the shift briefing and spend. */
  async open(): Promise<void> {
    const nowMs = Date.now()
    const fromMs = shiftSince(readTimestamp(localStorage, AWAY_SINCE_KEY), nowMs)
    const seq = ++this.seq
    this.state = { report: parseShift(null), spendUsd: null, sinceMs: fromMs, nowMs, loading: true }
    await this.deps.bringUp()
    this.paint()
    const state = await this.read(fromMs, nowMs)
    if (seq !== this.seq || this.deps.stopped()) return
    this.state = state
    this.paint()
  }

  /** The report nobody asked for, on coming back: it covers the terminals only when it has something to say, and
   * never once the person has started on something else. */
  async offer(): Promise<void> {
    const since = this.away.take()
    if (since === undefined) return
    const seq = ++this.seq
    const stillFree = this.deps.watchPerson()
    const state = await this.read(since, Date.now())
    if (seq !== this.seq || this.deps.stopped() || !stillFree()) return
    if (state.unread || isEmptyShift(state.report)) return
    this.state = state
    await this.deps.bringUp()
    this.paint()
  }

  private paint(): void {
    if (this.state) drawShift(this.el.ownerDocument, this.el, this.state, this.deps.handlers)
  }

  private async read(fromMs: number, nowMs: number): Promise<ShiftViewState> {
    const [shiftRes, spendRes] = await Promise.allSettled([
      this.backend.hubRead({ kind: 'shift', since: Math.floor(fromMs / 1000) }),
      this.backend.hubRead({ kind: 'desk_spend' }),
    ])
    const unread = shiftRes.status === 'rejected'
    const report = parseShift(unread ? null : shiftRes.value)
    const spendUsd = spendRes.status === 'fulfilled' ? parseDeskSpend(spendRes.value, reportIds(report)) : null
    return { report, spendUsd, sinceMs: fromMs, nowMs, unread }
  }
}
