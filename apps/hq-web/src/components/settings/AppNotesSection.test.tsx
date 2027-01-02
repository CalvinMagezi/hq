import { describe, expect, test } from 'bun:test'
import { renderToStaticMarkup } from 'react-dom/server'
import { AppKeyRow, NewKeyPanel } from './AppNotesSection'
import { defaultInbox, shortFolder } from '~/lib/appNotesApi'
import { settingsGroups } from '~/lib/settingsGroups'
import { searchSettings } from '~/lib/settingsSearch'
import { t } from '~/strings'

const KEY = {
  id: '0123456789ab',
  name: 'Example App',
  folders: ['Notebooks/Ideas'],
  inbox: 'Notebooks/Inbox/Example App',
  include_private: false,
  created_at: 0,
  last_used_at: null,
  hold: null,
}

describe('apps that read notes', () => {
  test('a row says what the app reads and where it saves', () => {
    const html = renderToStaticMarkup(<AppKeyRow appKey={KEY} nowMs={0} onRemove={() => {}} />)
    expect(html).toContain('Reads: Ideas')
    expect(html).toContain('Saves into: Inbox/Example App')
    expect(html).not.toContain(t('appnotes_private_on'))
  })

  test('private notes are said when they are on', () => {
    const html = renderToStaticMarkup(<AppKeyRow appKey={{ ...KEY, include_private: true }} nowMs={0} onRemove={() => {}} />)
    expect(html).toContain(t('appnotes_private_on'))
  })

  test('a key on hold says so', () => {
    const html = renderToStaticMarkup(<AppKeyRow appKey={{ ...KEY, hold: 'restored' }} nowMs={0} onRemove={() => {}} />)
    expect(html).toContain(t('appnotes_on_hold'))
  })

  test('a new key is shown with the warning that it is shown once', () => {
    const html = renderToStaticMarkup(<NewKeyPanel secret="hqx_example" onDone={() => {}} />)
    expect(html).toContain('hqx_example')
    expect(html).toContain(t('appnotes_key_once'))
  })

  test('the folder offered for a new app is one a path can hold', () => {
    expect(defaultInbox(' Example / App ')).toBe('Notebooks/Inbox/Example App')
    expect(defaultInbox('..')).toBe('')
    expect(shortFolder('Notebooks/Ideas')).toBe('Ideas')
  })

  test('the page is on the settings screen and found by search, and Lite has none', () => {
    const ids = (lite: boolean) => settingsGroups({ lite, hub: false }).flatMap((g) => g.rows.map((r) => r.id))
    expect(ids(false)).toContain('app_notes')
    expect(ids(true)).not.toContain('app_notes')
    expect(searchSettings({ lite: false, hub: false }, 'apps notes', (k) => t(k)).map((h) => h.row.id)).toContain('app_notes')
  })
})
