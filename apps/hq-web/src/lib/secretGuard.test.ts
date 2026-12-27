import { describe, expect, it } from 'bun:test'
import { findAllSecrets, findSecret, withCardRequest, withoutSecrets } from './secretGuard'
import { withoutSecret } from './secretGuard'

// Built from parts so no scanner reads this file as holding a real key.
const join = (...parts: string[]) => parts.join('')
const SK = join('sk-', 'synthetic0123456789abcdefABCDEF')
const STRIPE = join('pk_live_', 'synthetic0123456789abcd')
const GH = join('ghp_', 'syntheticABCDEF0123456789abcdefABCDEF')
const SLACK = join('xoxb-', '0123456789-synthetic')
const JWT = join('eyJhbGciOiJIUzI1NiJ9', '.', 'eyJzdWIiOiJzeW50aGV0aWMifQ', '.', 'c3ludGhldGljU2lnbmF0dXJl')
const BARE = join('Zk3Qx9Lm2Vb7Nc4Rt8Yp1Ws6Hd5Jf0Ga', 'Ke2')

describe('findSecret', () => {
  it.each([
    ['an sk- key', `use ${SK} please`],
    ['a live key', `key: ${STRIPE}`],
    ['a GitHub token', `my token ${GH}`],
    ['a Slack token', `bot ${SLACK}`],
    ['a JWT', `Authorization: Bearer ${JWT}`],
    ['an assignment', 'OPENAI_API_KEY' + '=abc123def456ghi789'],
    ['a private key block', '-----BEGIN ' + 'RSA PRIVATE KEY-----\nMIIE'],
    ['a bare random token', `here it is ${BARE}`],
    ['an HQ device token', `here it is ${join('hqw_', '0123456789abcdef'.repeat(4))}`],
    ['a chat bot token', `use ${join('MTIzNDU2Nzg5MDEyMzQ1Njc4', '.AAAAAA.', 'FakeToken0ForRedaction1Test2FakeToken3X')}`],
  ])('flags %s', (_name, text) => {
    expect(findSecret(text)).not.toBeNull()
  })

  it.each([
    'Can you summarize the meeting notes from Tuesday and send them to Dana?',
    'The token: expired message appears after a day, and max_tokens: 4096 is fine.',
    'Set the password to something memorable, we will do it later.',
    'see https://example.com/Docs/Page/Section1234567890AbcdefGhijklmnop/index',
    'commit 3f2a9c1d8e7b6a5f4e3d2c1b0a9f8e7d6c5b4a39 fixed it',
    'id 123e4567-e89b-12d3-a456-426614174000 is the thread',
    'apps/hq-web/src/components/chat/ChatComposerWithAVeryLongName.tsx changed',
    'SKIP_TOKEN_CHECK=true and API_KEY=changeme',
  ])('lets ordinary text through: %s', (text) => {
    expect(findSecret(text)).toBeNull()
  })

  it.each([
    'the spec is Topics-Design-and-Build-Spec-2026-12-04 in the vault',
    '(Settings-In-Chat-and-Devices-Build-Brief-2026-12-05)',
    'open Kitende-Fresh-Foods-Update-Q3-Report-2026, then send it',
    'see [[HQ-Edge-Mobile-Coding-Trial-and-Rust-Kotlin-Roadmap-2026-12-16]]',
    'Notebooks/Projects/Agent-HQ/Live-Eval-Scorecard-2026-12-27.md',
  ])('lets a hyphenated note name through: %s', (text) => {
    expect(findSecret(text)).toBeNull()
  })

  it.each([
    'key s887Mn5Ba7kWekr_rkJlZl5zEYzF3_5f3jGwuiy_PXk',
    'kQ9-xT2mP-vR7nL4-wB8cZ6-hY3dF5-jS1gN0aE',
    'Abc-Def-Ghi-Jkl-Mno-Pqr-Stu-Vwx-Yz1',
  ])('still flags random pieces joined by hyphens: %s', (text) => {
    expect(findSecret(text)).not.toBeNull()
  })

  it('points at the secret so it can be taken out of the draft', () => {
    const text = `before ${SK} after`
    const found = findSecret(text)!
    expect(text.slice(found.start, found.end)).toBe(SK)
    expect(withoutSecret(text, found, '[removed]')).toBe('before [removed] after')
  })

  it('points at the value, not the name, of an assignment', () => {
    const text = 'export STRIPE_SECRET' + '=abc123def456ghi789'
    const found = findSecret(text)!
    expect(text.slice(found.start, found.end)).toBe('abc123def456ghi789')
  })
})

describe('review fixes', () => {
  const PEM = ['-----BEGIN ' + 'RSA PRIVATE KEY-----', 'MIIEowIBAAKCAQEAsyntheticbodyline1', 'abcdEFGH1234syntheticbodyline2==', '-----END ' + 'RSA PRIVATE KEY-----'].join('\n')

  it('takes the whole PEM block out of the draft', () => {
    const out = withoutSecrets(`before\n${PEM}\nafter`, '[x]')
    expect(out).toBe('before\n[x]\nafter')
  })

  it('takes a truncated PEM header and its body lines out', () => {
    const cut = ['-----BEGIN ' + 'PRIVATE KEY-----', 'MIIEvQIBADANsynthetic', 'abcdEFGH1234synthetic'].join('\n')
    expect(withoutSecrets(`${cut}\n\nthanks`, '[x]')).toBe('[x]\n\nthanks')
  })

  it('takes out every secret, not only the first', () => {
    const text = `a ${SK} b ${GH} c`
    expect(findAllSecrets(text)).toHaveLength(2)
    expect(withoutSecrets(text, '[x]')).toBe('a [x] b [x] c')
  })

  it('adds the card request once however often it is clicked', () => {
    const request = 'Ask me with a card.'
    const once = withCardRequest(`my key ${SK}`, '[x]', request)
    expect(withCardRequest(once, '[x]', request)).toBe(once)
    expect(once.split(request)).toHaveLength(2)
  })

  it('flags a bare token that ends a sentence, not a hostname or file name', () => {
    expect(findSecret(`the key is ${BARE}.`)).not.toBeNull()
    expect(findSecret(`${BARE}. Thanks`)).not.toBeNull()
    expect(findSecret(`see ${BARE}.pem now`)).toBeNull()
  })
})
