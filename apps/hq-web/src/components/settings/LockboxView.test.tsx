import { describe, expect, test } from 'bun:test'
import { renderToStaticMarkup } from 'react-dom/server'
import { loginNameFrom, nameFrom, siteName, sitesFrom, whoName, type Lockbox } from '~/lib/lockboxApi'
import { LockboxSignIn } from './LockboxSignIn'
import { LockboxView } from './LockboxView'

const none = () => {}
const box = (over: Partial<Lockbox> = {}): Lockbox => ({
  items: [
    { name: 'notes', label: 'Notes, work', kind: 'api_key', origins: ['https://api.example.com'], send_as: 'bearer', on: true, updated_at: 0 },
  ],
  shut: false,
  trouble: null,
  permissions: [],
  uses: [],
  ...over,
})
const show = (b: Lockbox, adding = false, google: string | null = null, tool: string | null = null) =>
  renderToStaticMarkup(
    <LockboxView box={b} busy={false} canChange error={null} adding={adding} onAdding={none} onAdd={none} onRemove={none} onSwitch={none} onShut={none} onDisallow={none} onImport={none} google={google} onGoogle={none} onBeginGoogle={async () => null} onFinishGoogle={none} tool={tool} onTool={none} onBeginTool={async () => null} onFinishTool={none} onSignIn={none} onAnswerSignIn={none} onCloseSignIn={none} />,
  )

describe('the Lockbox screen', () => {
  test('a key is listed by what the owner calls it, with the only places it may go', () => {
    const html = show(box())
    expect(html).toContain('Notes, work')
    expect(html).toContain('api.example.com')
    expect(html).not.toContain('lockbox-shut')
  })

  test('after Stop everything it says it is shut and offers to open it', () => {
    const html = show(box({ shut: true, trouble: 'x' }))
    expect(html).toContain('lockbox-shut')
    expect(html).toContain('Open the Lockbox')
  })

  test('a permission names who holds it and what it allows', () => {
    const html = show(box({ permissions: [{ who: { agent: 'Claude' }, item: 'notes', access: 'read' }] }))
    expect(html).toContain('Claude')
    expect(html).toContain('May read with Notes, work')
  })

  test('a refused use is said to be refused', () => {
    const html = show(box({ uses: [{ at: 1_700_000_000, who: 'Claude', item: 'notes', what: 'GET api.example.com', ok: false }] }))
    expect(html).toContain('refused')
  })

  test('a tool can be connected by its name or by its address, and signed in to again', () => {
    const notion = { name: 'notion', label: 'Notion', kind: 'sign_in', origins: ['https://mcp.example.com'], send_as: 'bearer', on: true, updated_at: 0 } as const
    const b = box({ items: [{ ...notion, origins: [...notion.origins] }], known_tools: [{ label: 'Linear', url: 'https://mcp.example.com/l' }] })
    expect(show(b)).toContain('Connect a tool')
    expect(show(b)).toContain('Sign in again')
    const fresh = show(b, false, null, '')
    for (const words of ['Linear', 'Another tool', 'Address', 'I have a client ID']) expect(fresh).toContain(words)
    // Again: the address and the client are known, so there is nothing to type.
    const again = show(b, false, null, 'notion')
    expect(again).toContain('Continue to Notion')
    expect(again).not.toContain('Address')
  })

  test('a Google sign-in can be made, and made again without typing the client again', () => {
    const google = { name: 'google', label: 'Google, me@example.com', kind: 'sign_in', origins: ['https://oauth2.googleapis.com'], send_as: 'bearer', on: true, updated_at: 0 } as const
    expect(show(box())).not.toContain('Sign in again')
    expect(show(box({ items: [{ ...google, origins: [...google.origins] }] }))).toContain('Sign in again')
    expect(show(box(), false, '')).toContain('OAuth client, Desktop app')
    expect(show(box({ items: [{ ...google, origins: [...google.origins] }] }), false, 'google')).toContain('Leave this empty')
  })

  test('website logins stand apart, say whose they are, and a long list is searched', () => {
    const login = (n: number) => ({ name: `shop_${n}`, label: `shop${n}.example.com`, kind: 'website_login', origins: [`https://shop${n}.example.com`], send_as: 'nowhere', on: false, updated_at: 0 }) as const
    const some = (count: number) => Array.from({ length: count }, (_, n) => ({ ...login(n), origins: [...login(n).origins] }))
    const few = show(box({ items: some(2), accounts: { shop_1: 'sam@example.com' } }))
    expect(few).toContain('Typed only on shop1.example.com')
    expect(few).toContain('sam@example.com')
    expect(few).not.toContain('Find a site')
    const many = show(box({ items: some(20), imported: { added: 20, changed: 0, same: 1, left_out: 3 } }))
    expect(many.match(/"lockbox-item"/g)).toHaveLength(8)
    expect(many).toContain('12 more')
    expect(many).toContain('20 added, 0 updated, 1 already here, 3 left out.')
    expect(many).toContain('Delete it now')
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
    const login = (on: boolean) => ({ name: 'shop', label: 'Shop', kind: 'website_login', origins: ['https://shop.example.com'], send_as: 'nowhere', on, updated_at: 0 })
    expect(show(box({ items: [login(true)] }))).toContain('Sign in on Chrome')
    expect(show(box({ items: [login(false)] }))).not.toContain('Sign in on Chrome')
    expect(show(box({ items: [login(true)], shut: true }))).not.toContain('Sign in on Chrome')
    expect(show(box())).not.toContain('Sign in on Chrome')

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
