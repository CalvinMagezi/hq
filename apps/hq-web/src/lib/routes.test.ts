import { describe, expect, test } from 'bun:test'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { readFileSync } from 'node:fs'
import { MAC_OUT, PHONE_OUT, macFile, phoneFile } from '../../../../scripts/routes/build'
import { PLACES, ROUTE_TABLE, backToChatFrom, inNote, legacyRedirect, liteRedirect, phoneLink, placeOf, startPlace, targetHref } from './routes'
import { placesFor, toEdition } from './edition'
import { settingsGroups } from './settingsGroups'
import { t } from '~/strings'

const go = (pathname: string, search = '', hash = '', ctx = {}) => {
  const r = legacyRedirect({ pathname, search, hash }, ctx)
  return r && targetHref(r)
}

describe('settings rows', () => {
  test('every row opens its own page, never the Settings home', () => {
    for (const hub of [false, true]) {
      const paths = settingsGroups({ lite: false, hub }).flatMap((g) => g.rows.map((r) => r.path))
      for (const path of paths) if (path?.startsWith('/settings/')) expect([path, go(path)]).toEqual([path, null])
    }
  })
})

describe('route table (spec 01 checks 1 and 2)', () => {
  test('every old address redirects to the row that lists it', () => {
    for (const row of ROUTE_TABLE) {
      for (const old of row.replaces.filter((o) => !o.startsWith('/notes/'))) {
        const [path, query = ''] = old.replace('{id}', 'x1').split('?')
        const [p, h = ''] = path.split('#')
        const got = go(p, query ? `?${query}` : '', h)
        expect(got).not.toBeNull()
        expect(got!.split('#')[0].split('?')[0]).toBe(row.web.replace(':id', 'x1').split('?')[0])
      }
    }
  })
  test('no phone link carries a search query', () => {
    for (const row of ROUTE_TABLE) expect(row.phone ?? '').not.toContain('?q=')
  })
  test('notes ids pair with hq://notes/n/{id}', () => {
    expect(ROUTE_TABLE.find((r) => r.web === '/notes/n/:id')?.phone).toBe('hq://notes/n/{id}')
  })
  test('phoneOnly rows are flagged', () => {
    expect(ROUTE_TABLE.some((r) => r.phoneOnly)).toBe(true)
  })
})

describe('old addresses keep the item and the fragment', () => {
  test.each([
    ['/sessions', '?id=h-31', '', '/helpers/h-31'],
    ['/chat', '?thread=abc', '#x', '/chat/abc#x'],
    ['/tasks', '?task=T-12', '', '/tasks/T-12'],
    ['/vault/Projects/HQ/Plan.md', '', '', '/notes/Projects/HQ/Plan.md'],
    ['/vault', '', '', '/notes'],
    ['/notifications', '', '', '/inbox'],
    ['/usage', '', '', '/settings/spending'],
    ['/settings/assistant', '', '', '/settings'],
    ['/settings/speech', '', '', '/settings'],
    ['/settings/bogus', '', '', '/settings'],
  ])('%s%s%s', (path, search, hash, want) => {
    expect(go(path, search, hash)).toBe(want)
  })
  test('current addresses stay put', () => {
    for (const p of ['/chat', '/notes', '/inbox', '/helpers', '/tasks', '/settings/browser']) expect(go(p)).toBeNull()
  })
})

describe('the start place', () => {
  test('/ is Chat, and Notes on Lite', () => {
    expect(go('/')).toBe('/chat')
    expect(go('/', '', '', { edition: 'full' })).toBe('/chat')
    expect(go('/', '', '', { edition: 'lite' })).toBe('/notes')
    expect(startPlace('lite')).toBe('/notes')
  })
  test('a login link opens Chat, not Notes', () => {
    expect(go('/vault', '', '', { signInLink: true })).toBe('/chat')
  })
})

describe('Lite (spec 02)', () => {
  test('Chat and Helpers open Notes with a line', () => {
    expect(liteRedirect('/chat/abc')?.target.to).toBe('/notes')
    expect(liteRedirect('/helpers')?.notice).toEqual({ key: 'lite_no_place', place: 'helpers' })
    expect(liteRedirect('/topics/tp-1')?.notice).toEqual({ key: 'lite_no_place', place: 'topics' })
    expect(t('lite_no_place', { place: t('place_chat') })).toBe('This HQ is HQ Lite. It has no Chat.')
  })
  test('Spending opens This browser', () => {
    expect(liteRedirect('/settings/spending')?.target.to).toBe('/settings/browser')
  })
  test('Notes, Tasks and Inbox are left alone', () => {
    for (const p of ['/notes', '/notes/a/b', '/tasks', '/inbox']) expect(liteRedirect(p)).toBeNull()
  })
  test('the rail has Notes, Chat, Topics and Inbox, and Lite has Notes and Inbox', () => {
    expect(placesFor('lite').map((p) => p.id)).toEqual(['notes', 'inbox'])
    expect(placesFor('full').map((p) => p.id)).toEqual(['notes', 'chat', 'topics', 'inbox'])
    expect(placesFor('mobile').map((p) => p.id)).toEqual(['notes', 'chat', 'topics', 'inbox'])
    expect(placesFor(null).map((p) => p.id)).toEqual(['notes', 'inbox'])
  })
  test('toEdition only trusts known names', () => {
    expect(toEdition('lite')).toBe('lite')
  })
})

describe('places', () => {
  test('a sub-path lights its place', () => {
    expect(placeOf('/notes/Projects/HQ/Plan.md')).toBe('notes')
    expect(placeOf('/helpers/h-1')).toBe('helpers')
    expect(placeOf('/settings')).toBeNull()
    expect(placeOf('/topics/tp-1')).toBe('topics')
    expect(PLACES.length).toBe(6)
  })
  test('the phone link follows the place', () => {
    expect(phoneLink('/notes')).toBe('hq://notes')
  })
})

describe('manifest (spec 01)', () => {
  const m = JSON.parse(readFileSync(join(import.meta.dir, '../../public/manifest.json'), 'utf8'))
  test('names and colours', () => {
    expect(m.name).toBe('AgentHQ')
    expect(m.short_name).toBe('AgentHQ')
    expect(m.theme_color).toBe('#000000')
  })
  test('exactly three shortcuts to current addresses', () => {
    expect(m.shortcuts.map((s: { url: string }) => s.url)).toEqual(['/chat', '/notes', '/inbox'])
  })
})

test('a note is open only on a file or a note by id, not on the home, a folder, the Trash or health', () => {
  expect(inNote('/notes/Notebooks/Projects/Supplier%20quotes.md')).toBe(true)
  expect(inNote('/notes/Notebooks/Report.html')).toBe(true)
  expect(inNote('/notes/n/abc123')).toBe(true)
  expect(inNote('/notes')).toBe(false)
  expect(inNote('/notes/Notebooks/Projects')).toBe(false)
  expect(inNote('/notes/trash')).toBe(false)
  expect(inNote('/notes/health')).toBe(false)
  expect(inNote('/chat')).toBe(false)
})

test('Chat is the back button only on the first note of a visit that began in a chat', () => {
  const note = '/notes/Notebooks/Plan.md'
  expect(backToChatFrom({ from: '/chat', note }, note)).toBe(true)
  expect(backToChatFrom({ from: '/chat/abc', note }, note)).toBe(true)
  // A note reached after browsing the Vault is not the one the chat opened.
  expect(backToChatFrom({ from: '/chat', note }, '/notes/Notebooks/Other.md')).toBe(false)
  expect(backToChatFrom({ from: '/tasks', note }, note)).toBe(false)
  expect(backToChatFrom({ from: '/chatter', note }, note)).toBe(false)
  expect(backToChatFrom({ from: '', note }, note)).toBe(false)
})

describe('first load of an old address', () => {
  test('currentHref gives the new address, or null for a current one', async () => {
    const { currentHref } = await import('./routes')
    expect(currentHref({ pathname: '/tasks', search: '?task=tk-1', hash: '' })).toBe('/tasks/tk-1')
    expect(currentHref({ pathname: '/vault', search: '', hash: '' })).toBe('/notes')
    expect(currentHref({ pathname: '/sessions', search: '?id=h-1', hash: '' })).toBe('/helpers/h-1')
    expect(currentHref({ pathname: '/tasks', search: '', hash: '' })).toBeNull()
    expect(currentHref({ pathname: '/chat', search: '', hash: '' })).toBeNull()
  })
})

test("the Mac's and the phone's copies of the table are current (bun scripts/routes/build.ts)", () => {
  expect(readFileSync(MAC_OUT, 'utf8')).toBe(macFile())
  expect(readFileSync(PHONE_OUT, 'utf8')).toBe(phoneFile())
})
