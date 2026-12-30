import { describe, expect, test } from 'bun:test'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { KibiinaWordsCard } from './KibiinaWordsCard'

describe('KibiinaWordsCard', () => {
  test('names the circle and the computer, and shows no word before it is asked', () => {
    const out = renderToStaticMarkup(
      createElement(
        QueryClientProvider,
        { client: new QueryClient() },
        createElement(KibiinaWordsCard, {
          waiting: { circle: 'home', computer: 'laptop', seconds_left: 900 },
        }),
      ),
    )
    expect(out).toContain('The words for your circle home')
    expect(out).toContain('laptop started it')
    expect(out).toContain('Show the words')
    expect(out).not.toContain('<ol')
    expect(out).not.toContain('I wrote them down')
  })
})
