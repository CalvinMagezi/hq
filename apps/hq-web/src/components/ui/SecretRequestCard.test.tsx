import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { SecretRequestCard } from './SecretRequestCard'
import { secretReceiptText, type PendingSecretRequest } from '~/lib/secretsApi'

const sampleRequest: PendingSecretRequest = {
  request_id: 'req-123',
  thread_id: 'thread-1',
  host: 'laptop',
  target_kind: 'repo_env',
  cwd: '/srv/work/app',
  env_file: '.env.local',
  vars: [
    { name: 'STRIPE_KEY', label: 'Stripe Live Key', optional: false },
    { name: 'WEBHOOK_SECRET', optional: true },
  ],
  reason: 'Needed for billing integration tests',
  created_at: '2026-12-16T12:00:00Z',
  expires_at: '2026-12-16T12:15:00Z',
}

describe('SecretRequestCard', () => {
  test('renders exact destination, reason, masked password inputs with autocomplete off and spellcheck false, and actions', () => {
    const out = renderToStaticMarkup(
      createElement(SecretRequestCard, { request: sampleRequest }),
    )
    expect(out).toContain('Target: laptop -&gt; /srv/work/app/.env.local')
    expect(out).toContain('Needed for billing integration tests')
    expect(out).toContain('STRIPE_KEY')
    expect(out).toContain('Stripe Live Key')
    expect(out).toContain('WEBHOOK_SECRET')
    expect(out).toContain('type="password"')
    expect(out).toContain('autoComplete="off"')
    expect(out).toContain('spellCheck="false"')
    expect(out).toContain('Show STRIPE_KEY')
    expect(out).toContain('Cancel')
    expect(out).toContain('Save &amp; Deliver')
  })

  test('lists the accounts of a Lockbox request, and a request without them still shows its line', () => {
    const lockbox: PendingSecretRequest = {
      ...sampleRequest,
      target_kind: 'lockbox',
      env_file: 'Lockbox: acme_a (account alice), acme_b (account bob), typed on app.example.com only',
      vars: [{ name: 'password', label: 'Password', optional: false }],
      lockbox: {
        name: 'acme_a',
        label: 'Acme, alice',
        account: 'alice',
        more: [{ name: 'acme_b', label: 'Acme, bob', account: 'bob' }],
      },
    }
    const out = renderToStaticMarkup(createElement(SecretRequestCard, { request: lockbox }))
    expect(out).toContain('acme_a: alice')
    expect(out).toContain('acme_b: bob')
    expect(out).not.toContain('secret-input-username')
    // An older server sends no `lockbox` field: the one line still says it all.
    const { lockbox: _gone, ...old } = lockbox
    const older = renderToStaticMarkup(createElement(SecretRequestCard, { request: old }))
    expect(older).toContain('Lockbox: acme_a (account alice)')
    expect(older).not.toContain('data-testid="secret-account"')
  })

  test('formats permanent metadata-only receipt without secret values', () => {
    const delivered = secretReceiptText({
      status: 'delivered',
      request_id: 'req-123',
      vars_delivered: ['VAR1', 'VAR2'],
      target_summary: 'host:repo/.env.local',
    })
    expect(delivered).toBe('Delivered VAR1, VAR2 -> host:repo/.env.local (not saved in chat)')

    const cancelled = secretReceiptText({
      status: 'cancelled',
      request_id: 'req-123',
      vars_delivered: [],
      target_summary: 'host:repo/.env.local',
    })
    expect(cancelled).toBe('Cancelled secret request for host:repo/.env.local')
  })
})
