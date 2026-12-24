import { expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { FoldCard } from './FoldCard'

const draw = (open: boolean, note?: string) => renderToStaticMarkup(createElement(FoldCard, { title: 'GitHub', note, open, children: createElement('p', null, 'Steps') }))

test('a fold card is one line until it is opened', () => {
  expect(draw(false, 'Not connected')).toMatch(/^<details class="a-card a-fold"><summary>.*GitHub.*Not connected.*<\/summary><p>Steps/)
  expect(draw(true)).toMatch(/^<details class="a-card a-fold" open="">/)
})
