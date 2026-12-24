import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { SkipPermissionsButton } from './SkipPermissions'
import type { SkipPermissions } from '~/lib/useSkipPermissions'
import { MORNING_HOUR, minutesUntil } from '~/lib/skipPermissionsApi'
import { t } from '~/strings'

const skip = (active: boolean | null): SkipPermissions => ({
  status: active === null ? null : { active, still_waits: [] },
  busy: false,
  failed: false,
  clearFailed: () => {},
  turnOn: async () => true,
  turnOff: async () => true,
})
const button = (active: boolean | null) =>
  renderToStaticMarkup(createElement(SkipPermissionsButton, { skip: skip(active), onClick: () => {} }))

describe('skip permissions on the web', () => {
  test('until 7 AM is the next one, and one a few minutes off means tomorrow', () => {
    expect(minutesUntil(MORNING_HOUR, new Date(2026, 0, 10, 22, 0))).toBe(9 * 60)
    expect(minutesUntil(MORNING_HOUR, new Date(2026, 0, 10, 5, 30))).toBe(90)
    expect(minutesUntil(MORNING_HOUR, new Date(2026, 0, 10, 6, 57))).toBe(24 * 60 + 3)
  })

  test('the switch waits for HQ before it shows, and says in words when it is on', () => {
    expect(button(null)).toBe('')
    expect(button(false)).toContain('aria-pressed="false"')
    expect(button(false)).not.toContain(t('skip_perm_chip'))
    expect(button(true)).toContain('aria-pressed="true"')
    expect(button(true)).toContain(t('skip_perm_chip'))
  })
})
