import { expect, test } from 'bun:test'
import { renderToStaticMarkup } from 'react-dom/server'
import { SettlePill, settleOutput } from './SessionRow'
import type { SettleView } from '~/lib/sessionsApi'

const view = (over: Partial<SettleView>): SettleView => ({ state: 'done', closes_in_secs: null, report: null, ...over })
const html = (status: string, settle: SettleView | null) => renderToStaticMarkup(<SettlePill session={{ status: status as 'running', settle }} />)

test('a finished helper says whether HQ is deciding, it closes soon, or it is kept', () => {
  expect(html('running', view({ state: 'done' }))).toContain('Done, HQ is deciding')
  expect(html('running', view({ state: 'closing', closes_in_secs: 250 }))).toContain('Closing in 5 min')
  expect(html('running', view({ state: 'closing', closes_in_secs: 0 }))).toContain('Closing now')
  expect(html('running', view({ state: 'kept' }))).toContain('Kept open')
})

test('a working helper and a closed one show nothing', () => {
  expect(html('running', null)).toBe('')
  expect(html('stopped', view({ state: 'done' }))).toBe('')
})

test('the paths a helper named are shown as it wrote them', () => {
  expect(settleOutput({ settle: view({ report: { summary: 's', artifacts: ['A.md', 'B.md'] } }) })).toBe('Its output: A.md, B.md')
  expect(settleOutput({ settle: view({ report: null }) })).toBeNull()
  expect(settleOutput({})).toBeNull()
})
