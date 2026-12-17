import { useState } from 'react'
import { ChevronDown, ChevronRight } from 'lucide-react'
import { t } from '~/strings'
import { verdictDot, type AdviceRecord, type PendingAdvice } from '~/lib/advice'

const MS_PER_SECOND = 1000

function Pill({ call }: { call: PendingAdvice }) {
  const text = call.advisor
    ? t('advisor_consulting', { advisor: call.advisor, lens: call.lens })
    : t('advisor_consulting_unnamed', { lens: call.lens })
  return (
    <div role="status" className="mb-2 inline-flex max-w-full items-center gap-1.5 rounded-full border border-zinc-500/20 px-2.5 py-1 text-[11px] animate-pulse" style={{ color: 'var(--ink-muted)' }}>
      <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-zinc-500" aria-hidden="true" />
      <span className="truncate">{text}</span>
    </div>
  )
}

/** `defaultOpen` lets a test render the expanded view without a click. */
export function Chip({ advice, defaultOpen = false }: { advice: AdviceRecord; defaultOpen?: boolean }) {
  const [open, setOpen] = useState(defaultOpen)
  const seconds = Math.max(1, Math.round(advice.durationMs / MS_PER_SECOND))
  return (
    <div className="mt-2 mb-1 overflow-hidden rounded-xl border border-zinc-500/20 text-xs" data-verdict={advice.verdict}>
      <button
        type="button"
        onClick={() => setOpen(!open)}
        aria-expanded={open}
        className="flex min-h-9 w-full items-center gap-1.5 px-3 py-1.5 text-left transition-colors hover:bg-zinc-500/5"
      >
        <span className={`h-2 w-2 shrink-0 rounded-full ${verdictDot(advice.verdict)}`} aria-hidden="true" />
        <span className="shrink-0 text-[11px] font-semibold">{t('advisor_chip', { advisor: advice.advisor, lens: advice.lens })}</span>
        {!open && <span className="min-w-0 flex-1 truncate text-[11px] opacity-70">{advice.headline}</span>}
        {open && <span className="flex-1" />}
        {open ? <ChevronDown className="h-3.5 w-3.5 shrink-0" /> : <ChevronRight className="h-3.5 w-3.5 shrink-0" />}
      </button>
      {open && (
        <div className="space-y-2 border-t border-zinc-500/10 px-3 pb-2.5 pt-2 text-[13px] leading-relaxed">
          <p className="font-medium">{advice.headline}</p>
          {advice.points.length > 0 && (
            <ul className="list-disc space-y-0.5 pl-4">
              {advice.points.map((p, i) => <li key={i}>{p}</li>)}
            </ul>
          )}
          {advice.blindSpots.length > 0 && (
            <div>
              <p className="text-[11px] font-bold uppercase tracking-wider opacity-70">{t('advisor_blind_spots')}</p>
              <ul className="list-disc space-y-0.5 pl-4">
                {advice.blindSpots.map((p, i) => <li key={i}>{p}</li>)}
              </ul>
            </div>
          )}
          <p className="text-[11px] opacity-60">{t('advisor_footer', { family: advice.family, seconds })}</p>
        </div>
      )}
    </div>
  )
}

/** The second opinions on a reply: a pulsing pill while one is being asked for, a collapsed chip once it is back. */
export function AdvisorPanel({ pending, advice }: { pending?: PendingAdvice[]; advice?: AdviceRecord[] }) {
  if (!pending?.length && !advice?.length) return null
  return (
    <div>
      {pending?.map((p) => <Pill key={p.callId} call={p} />)}
      {advice?.map((a) => <Chip key={a.callId} advice={a} />)}
    </div>
  )
}
