import { expect, test } from 'bun:test'
import { readFileSync } from 'node:fs'
import { Glob } from 'bun'
import { renderToStaticMarkup } from 'react-dom/server'
import { Menu } from './Menu'

test('a menu button is named, says it opens a menu, and draws no items while closed', () => {
  const html = renderToStaticMarkup(
    <Menu label="Colours" button="…">
      <button type="button" role="menuitem">Red</button>
    </Menu>,
  )
  expect(html).toBe('<button type="button" class="a-ib" aria-haspopup="menu" aria-expanded="false" aria-label="Colours">…</button>')
})

test('a button with words of its own is not named twice', () => {
  expect(renderToStaticMarkup(<Menu worded label="Set status" button="Set status">{null}</Menu>)).not.toContain('aria-label')
})

test('small menus are made with Menu; only the two note menus, opened from a point, draw their own', () => {
  const own = [...new Glob('src/**/*.tsx').scanSync('.')].filter((f) => !f.includes('.test.') && /className="a-menu[ "]/.test(readFileSync(f, 'utf8')))
  expect(own.map((f) => f.split('/').pop()).sort()).toEqual(['ArchiveSweep.tsx', 'CopyPathMenu.tsx', 'ExportMenu.tsx'])
})
