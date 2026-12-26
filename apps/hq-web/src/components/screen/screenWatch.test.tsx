import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { WatchCard, watchTitle } from './ScreenWatch'
import type { WatchedScreen } from '~/lib/screenApi'
import { t } from '~/strings'

const seen: WatchedScreen = { id: 'desk', host: 'desk', who: 'HQ', step: 'Pressing Authorize', before: 'Looking at the screen', seq: 2, quiet_in_ms: 90_000 }
const card = (over: Partial<Parameters<typeof WatchCard>[0]> = {}) =>
  renderToStaticMarkup(createElement(WatchCard, { seen, picture: null, open: true, failure: null, onOpen: () => {}, onStop: () => {}, onTakeOver: () => {}, ...over }))

describe('watching HQ use a screen', () => {
  test('the title names who and which screen, in words a person reads', () => {
    expect(watchTitle(seen)).toBe(t('screen_watch_title', { who: 'HQ', name: 'desk' }))
    expect(watchTitle({ who: 'HQ', host: 'this-phone' })).toBe(t('screen_watch_title_phone', { who: 'HQ' }))
    expect(watchTitle({ who: 'HQ', host: 'native' })).toBe(t('screen_watch_title_here', { who: 'HQ' }))
    expect(watchTitle({ who: 'HQ', host: 'desk', phone: 'R58' })).toContain('R58')
  })

  test('the card says what is being done and offers Stop and Take over', () => {
    const html = card()
    expect(html).toContain('Pressing Authorize')
    expect(html).toContain('Looking at the screen')
    expect(html).toContain(t('screen_watch_stop'))
    expect(html).toContain(t('screen_watch_take_over'))
  })

  test('where the page already shows the screen there is only Stop', () => {
    const html = card({ open: undefined, onTakeOver: undefined })
    expect(html).toContain(t('screen_watch_stop'))
    expect(html).not.toContain(t('screen_watch_take_over'))
    expect(html).not.toContain('aria-expanded')
  })
})
