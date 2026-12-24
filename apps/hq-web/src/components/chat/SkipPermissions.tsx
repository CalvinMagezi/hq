import { Shield, ShieldOff } from 'lucide-react'
import { Sheet } from '~/components/ui/Sheet'
import { MORNING_HOUR, ONE_HOUR, THREE_HOURS, minutesUntil } from '~/lib/skipPermissionsApi'
import type { SkipPermissions } from '~/lib/useSkipPermissions'
import { t, tn } from '~/strings'
import { clockTime } from '~/lib/time'

type Done = Promise<boolean>

/** The chat head's switch. While on it says so in words on a wide screen and in colour everywhere. */
export function SkipPermissionsButton({ skip, onClick }: { skip: SkipPermissions; onClick: () => void }) {
  if (!skip.status) return null
  const on = skip.status.active
  const words = on ? t('skip_perm_on_title') : t('skip_perm_title')
  const Icon = on ? ShieldOff : Shield
  return (
    <button
      type="button"
      className={`a-ib sm${on ? ' hq-skip-on' : ''}`}
      aria-label={words}
      title={words}
      aria-pressed={on}
      onClick={onClick}
    >
      <Icon className="a-ic sm" aria-hidden="true" />
      {on && <span className="hq-skip-word">{t('skip_perm_chip')}</span>}
    </button>
  )
}

/** Turn it on until turned off, or for a while; while on, turn it off or change the timer. What still waits sits underneath, as HQ lists it. */
export function SkipPermissionsSheet({ skip, onClose }: { skip: SkipPermissions; onClose: () => void }) {
  const status = skip.status
  if (!status) return null
  const on = status.active
  const run = (call: () => Done) => void call().then((ok) => ok && onClose())
  const timer = (label: string, minutes: () => number) => (
    <button type="button" className="a-btn secondary" disabled={skip.busy} onClick={() => run(() => skip.turnOn(minutes()))}>
      {label}
    </button>
  )
  const until = status.ends_at ? t('skip_perm_on_until', { time: clockTime(status.ends_at * 1000) }) : t('skip_perm_on_body')
  return (
    <Sheet title={on ? t('skip_perm_on_title') : t('skip_perm_title')} onClose={onClose} busy={skip.busy}>
      <div className="flex flex-col gap-3">
        <p className="a-body-sm a-muted">{on ? until : t('skip_perm_body')}</p>
        {on && !!status.ran && <p className="a-body-sm a-muted">{tn('skip_perm_ran', status.ran)}</p>}
        <button type="button" className="a-btn" disabled={skip.busy} onClick={() => run(on ? skip.turnOff : () => skip.turnOn())}>
          {on ? t('skip_perm_turn_off') : t('skip_perm_turn_on')}
        </button>
        <h3 className="a-h3">{t('skip_perm_timer_title')}</h3>
        <div className="grid grid-cols-3 gap-2">
          {timer(t('walk_away_1h'), () => ONE_HOUR)}
          {timer(t('walk_away_3h'), () => THREE_HOURS)}
          {timer(t('walk_away_until_morning'), () => minutesUntil(MORNING_HOUR, new Date()))}
        </div>
        {skip.failed && (
          <p className="a-body-sm a-warn-t" role="alert">
            {t('walk_away_failed')}
          </p>
        )}
        {status.still_waits.length > 0 && (
          <>
            <h3 className="a-h3">{t('skip_perm_waits_title')}</h3>
            <ul className="a-body-sm a-muted">
              {status.still_waits.map((line) => (
                <li key={line}>{line}</li>
              ))}
            </ul>
          </>
        )}
      </div>
    </Sheet>
  )
}
