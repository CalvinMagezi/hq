import { screenStates, type ScreenFact } from '~/lib/screenState'
import type { ScreenComputer, ScreenUnlockRecord } from '~/lib/screenApi'
import { dayAndTime } from '~/lib/time'
import { t } from '~/strings'

function factWords(fact: ScreenFact, name: string): string {
  if (fact.kind === 'locked') return t('screen_state_locked', { name })
  if (fact.kind === 'sleeping') return t('screen_state_sleeping', { name })
  return fact.percent === undefined ? t('screen_state_battery_unknown', { name }) : t('screen_state_battery', { name, percent: fact.percent })
}

/** One line for each thing worth knowing about a computer, and who unlocked it from afar. */
export function ScreenStates({ computers, nameOf }: { computers: ScreenComputer[]; nameOf: (host: string) => string }) {
  const states = screenStates(computers)
  if (states.length === 0) return null
  const unlockWords = (u: ScreenUnlockRecord, name: string) => t('screen_unlocked_by', { name, from: u.from, time: dayAndTime(u.at * 1000) })
  return (
    <ul className="hq-screen-states">
      {states.map(({ host, facts, unlocks }) => {
        const name = nameOf(host)
        const [latest, ...earlier] = unlocks
        return (
          <li key={host} className="hq-screen-note a-body-sm">
            {facts.map((fact) => (
              <p key={fact.kind}>{factWords(fact, name)}</p>
            ))}
            {latest && <p>{unlockWords(latest, name)}</p>}
            {earlier.length > 0 && (
              <details>
                <summary>{t('screen_unlocked_earlier', { name })}</summary>
                {earlier.map((u) => (
                  <p key={`${u.at} ${u.from}`}>{unlockWords(u, name)}</p>
                ))}
              </details>
            )}
          </li>
        )
      })}
    </ul>
  )
}
