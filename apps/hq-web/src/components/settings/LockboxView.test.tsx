import { describe, expect, test } from 'bun:test'
import { renderToStaticMarkup } from 'react-dom/server'
import { loginNameFrom, nameFrom, siteName, sitesFrom, whoName, type GooglePlace, type Lockbox, type LockboxCaller } from '~/lib/lockboxApi'
import { afterEnd, chosenFrom, companyOf, finishedSince, levelOf, levelsFor, secondsFor, whoKey } from '~/lib/lockboxLevels'
import { GoogleFound } from './ConnectGoogle'
import { LockboxSignIn } from './LockboxSignIn'
import { LockboxView, type LockboxSheet, type LockboxTab } from './LockboxView'

const none = () => {}
const claude: LockboxCaller = { who: { agent: 'Claude (connection 1)' }, name: 'Claude', kind: 'connection', max: 'act', asks: true }
const chatgpt: LockboxCaller = { who: { agent: 'ChatGPT (connection 2)' }, name: 'ChatGPT', kind: 'connection', max: 'act', asks: false }
const helpers: LockboxCaller = { who: 'helpers', name: 'Coding helpers', kind: 'helpers', max: 'change', asks: true }
const signIn = (name: string, label: string, site: string) => ({ name, label, kind: 'sign_in', origins: [`https://${site}`], send_as: 'bearer' as const, on: true, updated_at: 5 })
const login = (name: string, site: string, on = true) => ({ name, label: site, kind: 'website_login', origins: [`https://${site}`], send_as: 'nowhere' as const, on, updated_at: 0 })
const key = { name: 'notes', label: 'Notes, work', kind: 'api_key', origins: ['https://api.example.com'], send_as: 'bearer' as const, on: true, updated_at: 0 }
const box = (over: Partial<Lockbox> = {}): Lockbox => ({ items: [key], shut: false, trouble: null, permissions: [], uses: [], callers: [claude, chatgpt, helpers], ...over })

interface At { tab?: LockboxTab; sheet?: LockboxSheet | null; wide?: boolean }
const show = (b: Lockbox, { tab = 'tools', sheet = null, wide = false }: At = {}) =>
  renderToStaticMarkup(
    <LockboxView box={b} tab={tab} onTab={none} wide={wide} busy={false} canChange error={null} sheet={sheet} onSheet={none} onAdd={none} onRemove={none} onSwitch={none} onShut={none} onLevel={none} onDisallow={none} onImport={none} onBeginGoogle={async () => null} onFinishGoogle={none} onBeginTool={async () => null} onFinishTool={none} onBeginGitHub={async () => null} onSignIn={none} onAnswerSignIn={none} onCloseSignIn={none} />,
  )

describe('the Lockbox screen', () => {
  test('a tool is listed with everybody who may use it, and nobody who may not', () => {
    const b = box({ permissions: [{ who: claude.who, item: 'notes', access: 'read' }, { who: chatgpt.who, item: 'notes', access: 'off' }] })
    expect(show(b)).toContain('Notes, work')
    expect(show(b)).toContain('HQ, Claude<')
    expect(show(b)).not.toContain('lockbox-shut')
  })

  test('with room, each agent stands beside each tool with its level, and has no tab of its own', () => {
    const html = show(box({ permissions: [{ who: claude.who, item: 'notes', access: 'act' }] }), { wide: true, tab: 'agents' })
    for (const words of ['Claude in Notes, work: Act. Change', 'ChatGPT in Notes, work: Off. Change', 'Coding helpers in Notes, work: Asks first. Change']) expect(html).toContain(words)
    expect(html).not.toContain('>Agents<')
  })

  test('after Stop everything it says it is shut and offers to open it', () => {
    const html = show(box({ shut: true, trouble: 'x' }))
    expect(html).toContain('lockbox-shut')
    expect(html).toContain('Open the Lockbox')
  })

  test('a permission for somebody with no line of their own can still be taken back', () => {
    const b = box({ permissions: [{ who: { device: 'Old tablet' }, item: 'notes', access: 'read' }, { who: claude.who, item: 'notes', access: 'read' }] })
    const html = show(b, { tab: 'agents' })
    expect(html).toContain('Old tablet')
    expect(html).toContain('May read with Notes, work')
    expect(html.match(/"lockbox-permission"/g)).toHaveLength(1)
    expect(show(b, { wide: true })).toContain('Old tablet')
  })

  test("a tool's sheet says who used it by the name the owner knows, and that a use was refused", () => {
    const html = show(box({ uses: [{ at: 1_700_000_000, who: 'Claude (connection 1)', item: 'notes', what: 'GET api.example.com', ok: false }] }), { sheet: { kind: 'item', name: 'notes' } })
    expect(html).toContain('<b>Claude</b>')
    expect(html).toContain('refused')
    expect(html).not.toContain('is connected')
    expect(show(box({ items: [signIn('notion', 'Notion', 'mcp.example.com')] }), { sheet: { kind: 'item', name: 'notion', fresh: true } })).toContain('Notion is connected')
  })

  test('the level sheet offers only what that agent can have there, and says where the reading goes', () => {
    const at = (who: LockboxCaller, name: string) => show(box({ items: [key, signIn('notion', 'Notion', 'mcp.example.com')] }), { sheet: { kind: 'level', name, who: whoKey(who.who), from: null } })
    expect(at(claude, 'notion').match(/type="radio"/g)).toHaveLength(4)
    expect(at(claude, 'notion')).toContain('goes to Anthropic')
    expect(at(claude, 'notes').match(/type="radio"/g)).toHaveLength(3)
    expect(at(helpers, 'notion').match(/type="radio"/g)).toHaveLength(3)
    expect(at(helpers, 'notion')).not.toContain('deletes')
  })

  test('a tool HQ knows needs nothing typed, and shows who gets in before the sign-in', () => {
    const b = box({ items: [signIn('notion', 'Notion', 'mcp.notion.example')], known_tools: [{ label: 'Linear', url: 'https://mcp.example.com/l' }, { label: 'Notion', url: 'https://mcp.notion.example/mcp' }] })
    expect(show(b)).toContain('Linear')
    expect(show(b).match(/Notion/g)).toHaveLength(1)
    const known = show(b, { sheet: { kind: 'tool', known: { label: 'Linear', url: 'https://mcp.example.com/l' } } })
    for (const words of ['Continue to Linear', 'Who may use it', 'What an agent reads goes to']) expect(known).toContain(words)
    expect(known).not.toContain('Address')
    const other = show(b, { sheet: { kind: 'tool' } })
    for (const words of ['Address', 'I have a client ID', 'Who may use it']) expect(other).toContain(words)
    // Again: the address and the client are known and the levels stay, so there is nothing to choose.
    const again = show(b, { sheet: { kind: 'tool', again: 'notion' } })
    expect(again).toContain('Continue to Notion')
    for (const words of ['Address', 'Who may use it']) expect(again).not.toContain(words)
  })

  test('a Google sign-in can be made, and made again without typing the client again', () => {
    const google = signIn('google', 'Google, me@example.com', 'oauth2.googleapis.com')
    expect(show(box(), { sheet: { kind: 'google', again: '' } })).toContain('OAuth client, Desktop app')
    const again = show(box({ items: [google] }), { sheet: { kind: 'google', again: 'google' } })
    expect(again).toContain('Use another client ID')
    expect(again).not.toContain('Who may use it')
    expect(show(box({ items: [google] }), { sheet: { kind: 'item', name: 'google' } })).toContain('Sign in again')
  })

  test('GitHub is one press with nothing to type, and signs in again from its own sheet', () => {
    expect(show(box())).toContain('GitHub')
    const open = show(box(), { sheet: { kind: 'github', again: '' } })
    for (const words of ['Continue to GitHub', 'Who may use it']) expect(open).toContain(words)
    expect(open).not.toContain('<input')
    const b = box({ items: [signIn('github', 'GitHub, octo', 'api.github.com')] })
    expect(show(b, { wide: true })).toContain('Code, pull requests, issues')
    expect(show(b)).not.toContain('class="lb-pick" type="button">GitHub')
    expect(show(b, { sheet: { kind: 'item', name: 'github' } })).toContain('Sign in again')
    expect(show(b, { sheet: { kind: 'github', again: 'github' } })).not.toContain('Who may use it')
  })

  test('a Google client HQ found on a computer is said by the computer it is on', () => {
    const [one, two] = [{ computer: 'laptop', setup: 'gws' }, { computer: 'native', setup: 'gws' }]
    const found = (places: GooglePlace[], picked: GooglePlace) => renderToStaticMarkup(<GoogleFound places={places} picked={picked} disabled={false} onPick={none} />)
    expect(found([one], one)).toContain('HQ found yours on laptop')
    expect(found([one], one)).not.toContain('<select')
    expect(found([one, two], two)).toContain('HQ found yours on this computer')
    expect(found([one, two], two)).toContain('laptop, gws')
  })

  test('website logins stand apart, say whose they are, and a long list is searched', () => {
    const some = (count: number) => Array.from({ length: count }, (_, n) => login(`shop_${n}`, `shop${n}.example.com`))
    const few = show(box({ items: some(2), accounts: { shop_1: 'sam@example.com' } }), { tab: 'logins' })
    expect(few).toContain('Typed only on shop1.example.com')
    expect(few).toContain('sam@example.com')
    expect(few).not.toContain('Find a site')
    const many = show(box({ items: some(20), imported: { added: 20, changed: 0, same: 1, left_out: 3 } }), { tab: 'logins' })
    expect(many.match(/"lockbox-item"/g)).toHaveLength(8)
    expect(many).toContain('12 more')
    expect(many).toContain('20 added, 0 updated, 1 already here, 3 left out.')
    expect(many).toContain('Delete it now')
    expect(show(box({ items: some(2) }))).not.toContain('shop1')
  })

  test('a login has no levels, and a tool the owner has a password for is offered as a connection', () => {
    const known_tools = [{ label: 'Linear', url: 'https://mcp.linear.example/mcp' }]
    const b = box({ items: [login('lin', 'linear.example')], known_tools })
    expect(show(b, { tab: 'logins' })).toContain('Connect Linear instead')
    expect(show(b, { sheet: { kind: 'item', name: 'lin' } })).not.toContain('Who may use it')
    expect(show(b, { sheet: { kind: 'login' } })).not.toContain('Who may use it')
    expect(show(box({ items: [login('lin', 'notlinear.example')], known_tools }), { tab: 'logins' })).not.toContain('instead')
  })

  test('names, sites and holders are read from plain words', () => {
    expect(nameFrom('Notion, Work ')).toBe('notion-work')
    expect(nameFrom('!!')).toBe('')
    expect(nameFrom('a'.repeat(47) + ' b')).toBe('a'.repeat(47))
    expect(loginNameFrom('My shop')).toBe('my_shop')
    expect(loginNameFrom('9gag ' + 'a'.repeat(40))).toHaveLength(32)
    expect(sitesFrom('a.example.com, b.example.com\n')).toEqual(['a.example.com', 'b.example.com'])
    expect(siteName('https://a.example.com')).toBe('a.example.com')
    expect(whoName({ device: 'Air' })).toBe('Air')
  })

  test('a login that is on can be signed in from here, and the card it raises is shown whole', () => {
    const at = (items: Lockbox['items'], shut = false) => show(box({ items, shut }), { tab: 'logins', wide: true })
    expect(at([login('shop', 'shop.example.com')])).toContain('Sign in on Chrome')
    expect(at([login('shop', 'shop.example.com', false)])).not.toContain('Sign in on Chrome')
    expect(at([login('shop', 'shop.example.com')], true)).not.toContain('Sign in on Chrome')

    const asked = renderToStaticMarkup(
      <LockboxSignIn shown={{ name: 'shop', error: null, run: { id: '1', state: 'waiting', card: 'val_1', title: 'Sign in to shop.example.com with Shop?', text: 'Login: Shop (shop)' } }} busy={false} onAnswer={none} onChoose={none} onClose={none} />,
    )
    for (const words of ['Sign in to shop.example.com with Shop?', 'Login: Shop (shop)', 'Allow', 'Not now']) expect(asked).toContain(words)
    const which = renderToStaticMarkup(
      <LockboxSignIn shown={{ name: 'shop', error: null, run: { id: '1', state: 'choose', choices: [{ computer: 'desk', profile: 'p1', label: 'Work' }] } }} busy={false} onAnswer={none} onChoose={none} onClose={none} />,
    )
    expect(which).toContain('Work on desk')
  })
})

describe('levels', () => {
  test('a permission that ran out counts for nothing', () => {
    const b = box({ permissions: [{ who: claude.who, item: 'notes', access: 'read', until: 100 }] })
    expect(levelOf(b, claude, 'notes', 99_000)).toBe('read')
    expect(levelOf(b, claude, 'notes', 101_000)).toBe('unset')
    expect(levelOf(b, chatgpt, 'notes', 0)).toBe('off')
  })

  test('a new tool lets connected apps look and shuts helpers out; a new key says nothing for those who ask', () => {
    const all = [claude, chatgpt, helpers]
    expect(chosenFrom(all, {}, false).map((c) => c.access)).toEqual(['read', 'read', 'off'])
    expect(chosenFrom(all, { [whoKey(claude.who)]: 'act' }, false)[0]).toEqual({ who: claude.who, access: 'act' })
    expect(chosenFrom(all, {}, true)).toEqual([{ who: chatgpt.who, access: 'off' }])
    expect(levelsFor(helpers, true)).toEqual(['off', 'read'])
  })

  test('a level with an end says what is left after it, and today ends at midnight', () => {
    const lasting = box({ permissions: [{ who: claude.who, item: 'notes', access: 'read' }] })
    expect(afterEnd(lasting, claude, 'notes', 'act', 0)).toBe('read')
    expect(afterEnd(lasting, claude, 'notes', 'read', 0)).toBe('unset')
    const ending = box({ permissions: [{ who: claude.who, item: 'notes', access: 'act', until: 100, then: 'off' }] })
    expect(afterEnd(ending, claude, 'notes', 'read', 0)).toBe('off')
    expect(secondsFor('always', 0)).toBeUndefined()
    expect(secondsFor('hour', 0)).toBe(3600)
    expect(secondsFor('today', Date.UTC(2026, 0, 1, 23, 0, 0), 'UTC')).toBe(3600)
    expect(secondsFor('today', Date.UTC(2026, 0, 1, 23, 59, 59), 'UTC')).toBe(60)
  })

  test('one the owner stopped starts off on the next tool or key', () => {
    const stopped = { ...claude, shut_out: true }
    expect(chosenFrom([stopped, chatgpt], {}, false).map((c) => c.access)).toEqual(['off', 'read'])
    expect(chosenFrom([stopped], {}, true)).toEqual([{ who: claude.who, access: 'off' }])
  })

  test('a finished sign-in is the new one, or the one being renewed, and not another that renewed itself', () => {
    const notion = signIn('notion', 'Notion', 'mcp.example.com')
    const linear = signIn('linear', 'Linear', 'mcp.example.org')
    const newer = { ...notion, updated_at: 9 }
    expect(finishedSince({ before: [notion], again: '' }, [newer])).toBeUndefined()
    expect(finishedSince({ before: [notion], again: '' }, [newer, linear])).toBe('linear')
    expect(finishedSince({ before: [notion, linear], again: 'notion' }, [notion, linear])).toBeUndefined()
    expect(finishedSince({ before: [notion, linear], again: 'notion' }, [newer, linear])).toBe('notion')
  })

  test('the company is named only when the name says it', () => {
    expect(companyOf('ChatGPT')).toBe('OpenAI')
    expect(companyOf('My robot')).toBeNull()
  })
})
