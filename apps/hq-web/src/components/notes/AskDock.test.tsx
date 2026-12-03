import { describe, expect, mock, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { RouterProvider, createMemoryHistory, createRootRoute, createRouter } from '@tanstack/react-router'

// The dock reads the chat socket from context; a test needs no socket, only the shape.
// Everything else the module exports stays real, so a test file that runs after this one is unaffected.
const real = await import('~/context/WebSocketContext')
mock.module('~/context/WebSocketContext', () => ({ ...real, useWS: () => ({ send: () => true, connected: true }) }))

const { AskDock, AskReply } = await import('./AskDock')

const PATH = 'Notebooks/Plan.md'

async function render() {
  const router = createRouter({
    routeTree: createRootRoute({ component: () => createElement(AskDock, { path: PATH }) }),
    history: createMemoryHistory({ initialEntries: ['/'] }),
  })
  await router.load()
  return renderToStaticMarkup(createElement(RouterProvider, { router }))
}

const reply = (over: Partial<Parameters<typeof AskReply>[0]> = {}) =>
  renderToStaticMarkup(
    createElement(AskReply, { words: 'What is left?', state: { working: true, reply: '' }, needsOk: false, onOpenChat: () => {}, onClose: () => {}, ...over }),
  )

describe('Ask HQ in a note', () => {
  test('with nothing asked there is the field and no card', async () => {
    const html = await render()
    expect(html).toContain('placeholder="Ask HQ about this note"')
    expect(html).not.toContain('Open in chat')
  })

  test('while HQ answers the card says so and offers the chat', () => {
    const html = reply()
    expect(html).toContain('You asked: What is left?')
    expect(html).toContain('HQ is answering')
    expect(html).toContain('Open in chat')
  })

  test('once answered the card shows the first lines of the reply', () => {
    const html = reply({ state: { working: false, reply: 'Two items are left.\nSend the quote.' } })
    expect(html).toContain('Two items are left.')
    expect(html).toContain('Send the quote.')
    expect(html).not.toContain('HQ is answering')
  })

  test('a long reply stops at six lines and points to the chat for the rest', () => {
    const html = reply({ state: { working: false, reply: Array.from({ length: 9 }, (_, i) => `Line ${i + 1}`).join('\n') } })
    expect(html).toContain('Line 6')
    expect(html).not.toContain('Line 7')
    expect(html).toContain('The rest is in the chat.')
  })

  test('a request waiting for the person is named, not left looking like slow work', () => {
    const html = reply({ needsOk: true })
    expect(html).toContain('waiting in Needs you')
    expect(html).not.toContain('HQ is answering')
  })
})
