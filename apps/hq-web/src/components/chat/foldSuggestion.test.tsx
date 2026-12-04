import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { FoldSuggestion } from './FoldSuggestion'

describe('a fold suggestion', () => {
  test('says what HQ would fold, how many messages, and offers Fold and Not now', () => {
    const out = renderToStaticMarkup(createElement(FoldSuggestion, { offer: { name: 'Supplier quote', messageIds: Array.from({ length: 12 }, (_, i) => `m${i}`) }, onDone: () => undefined }))
    expect(out).toContain('New subject.')
    expect(out).toContain('Fold “Supplier quote” (12 messages) into a topic?')
    expect(out).toContain('>Fold<')
    expect(out).toContain('>Not now<')
  })
})
