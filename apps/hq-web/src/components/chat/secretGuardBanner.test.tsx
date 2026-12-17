import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { t } from '~/strings'
import { ChatComposer } from './ChatComposer'

const noop = () => {}
// Built from parts so no scanner reads this file as holding a real key.
const KEY = ['sk-', 'synthetic0123456789abcdefABCDEF'].join('')

function composer(value: string): string {
  return renderToStaticMarkup(
    createElement(QueryClientProvider, { client: new QueryClient() }, createElement(ChatComposer, {
      value,
      onChange: noop,
      onSend: noop,
      onStop: noop,
      running: false,
      attachments: [],
      onAddFiles: noop,
      onRemoveAttachment: noop,
      onRetryAttachment: noop,
      connected: true,
    })),
  )
}

describe('the composer paste guard banner', () => {
  test('shows with its three choices when the draft holds a key', () => {
    const html = composer(`please use ${KEY} for staging`)
    expect(html).toContain('data-testid="secret-guard"')
    expect(html).toContain(t('secret_guard_use_card'))
    expect(html).toContain(t('secret_guard_edit'))
    expect(html).toContain(t('secret_guard_send_anyway'))
  })

  test('stays away for ordinary prose', () => {
    expect(composer('Can you draft the weekly update for Thursday?')).not.toContain('secret-guard')
  })
})
