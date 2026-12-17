// Second opinions: `hq_advise` calls streamed as `advisor_start` / `advisor_end`, and the finished
// ones the server saves on the reply as `meta.advice`. Both carry the same fields.

export interface AdviceRecord {
  callId: string
  advisor: string
  family: string
  lens: string
  /** `looks_solid`, `concerns` or `rethink`; also `refused`, `declined`, `unavailable`, `error` or `cancelled`. */
  verdict: string
  headline: string
  points: string[]
  blindSpots: string[]
  durationMs: number
}

/** A call that has started and not ended: the live pill above the reply. */
export interface PendingAdvice {
  callId: string
  advisor: string
  lens: string
}

const str = (v: unknown) => (typeof v === 'string' ? v : '')
const strList = (v: unknown) => (Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string') : [])

/** Reads one advice object from a socket frame or from `meta.advice`; null when it has no call id. */
export function toAdvice(raw: unknown): AdviceRecord | null {
  if (!raw || typeof raw !== 'object') return null
  const o = raw as Record<string, unknown>
  const callId = str(o.call_id)
  if (!callId) return null
  return {
    callId,
    advisor: str(o.advisor),
    family: str(o.family),
    lens: str(o.lens),
    verdict: str(o.verdict),
    headline: str(o.headline),
    points: strList(o.points),
    blindSpots: strList(o.blind_spots),
    durationMs: typeof o.duration_ms === 'number' ? o.duration_ms : 0,
  }
}

export function toAdviceList(raw: unknown): AdviceRecord[] | undefined {
  if (!Array.isArray(raw)) return undefined
  const list = raw.map(toAdvice).filter((a): a is AdviceRecord => a !== null)
  return list.length > 0 ? list : undefined
}

/** Dot colour classes by verdict: muted green, amber, coral; anything else is neutral. */
export function verdictDot(verdict: string): string {
  if (verdict === 'looks_solid') return 'bg-emerald-500/60'
  if (verdict === 'concerns') return 'bg-amber-400'
  if (verdict === 'rethink') return 'bg-red-400'
  return 'bg-zinc-500'
}
