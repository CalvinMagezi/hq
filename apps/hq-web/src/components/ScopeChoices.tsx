import { SCOPE_CHOICES, type GrantScope } from '~/lib/connectorApi'
import { t } from '~/strings'

export const scopeTitle = (scope: GrantScope) => {
  const found = SCOPE_CHOICES.find((s) => s.id === scope)
  return found ? t(found.title) : scope
}

/** The levels a connected app can have, one to pick. */
export function ScopeChoices({ value, onPick, label }: { value: GrantScope; onPick: (scope: GrantScope) => void; label: string }) {
  return (
    <div role="radiogroup" aria-label={label} className="flex flex-col gap-2">
      {SCOPE_CHOICES.map((choice) => {
        const chosen = value === choice.id
        return (
          <button
            key={choice.id}
            type="button"
            role="radio"
            aria-checked={chosen}
            className="a-rcard"
            style={chosen ? { borderColor: 'var(--ink)' } : undefined}
            onClick={() => onPick(choice.id)}
          >
            <i className="a-radio" aria-hidden="true" />
            <span>
              <b>{t(choice.title)}</b>
              <span>{t(choice.line)}</span>
            </span>
          </button>
        )
      })}
    </div>
  )
}
