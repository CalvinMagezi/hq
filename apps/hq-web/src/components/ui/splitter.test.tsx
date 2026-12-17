import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { acceptWidth, clampWidth, Splitter, widthForKey } from './Splitter'
import { DETAIL_MIN, paneMax, Panes } from './Panes'

describe('splitter widths', () => {
  test('a width stays between the limits, in whole pixels', () => {
    expect(clampWidth(100, 200, 500)).toBe(200)
    expect(clampWidth(900, 200, 500)).toBe(500)
    expect(clampWidth(320.6, 200, 500)).toBe(321)
    expect(clampWidth(Number.NaN, 200, 500)).toBe(200)
  })
  test('a limit below the minimum gives the minimum, so a narrow window never makes a pane vanish', () => {
    expect(clampWidth(400, 260, 120)).toBe(260)
  })
  test('arrows follow the side the pane grows toward', () => {
    expect(widthForKey('ArrowRight', false, 300, 200, 560, 'right')).toBe(316)
    expect(widthForKey('ArrowLeft', false, 300, 200, 560, 'right')).toBe(284)
    // A pane on the right of its handle grows when the handle moves left.
    expect(widthForKey('ArrowLeft', false, 300, 200, 560, 'left')).toBe(316)
    expect(widthForKey('ArrowRight', true, 300, 200, 560, 'left')).toBe(236)
  })
  test('Home and End go to the limits and other keys are left alone', () => {
    expect(widthForKey('Home', false, 300, 200, 560, 'right')).toBe(200)
    expect(widthForKey('End', false, 300, 200, 560, 'right')).toBe(560)
    expect(widthForKey('a', false, 300, 200, 560, 'right')).toBeNull()
  })
  test('the open item keeps its room when the others are wide', () => {
    expect(paneMax(640, 1600, 320)).toBe(640)
    expect(paneMax(640, 1100, 320)).toBe(1100 - 320 - DETAIL_MIN)
    expect(paneMax(640, 700, 320)).toBe(0)
  })
  test('a saved width that is not a sensible number is ignored', () => {
    expect(acceptWidth(320)).toBe(true)
    expect(acceptWidth('320')).toBe(false)
    expect(acceptWidth(-5)).toBe(false)
    expect(acceptWidth(Number.NaN)).toBe(false)
  })
})

describe('the handle', () => {
  const html = renderToStaticMarkup(
    createElement(Splitter, { label: 'Folders width', width: 300, min: 200, max: () => 560, pane: 'left', onChange: () => {}, onReset: () => {} }),
  )
  test('is a vertical separator a keyboard can reach, with its value', () => {
    expect(html).toContain('role="separator"')
    expect(html).toContain('aria-orientation="vertical"')
    expect(html).toContain('aria-label="Folders width"')
    expect(html).toContain('aria-valuenow="300"')
    expect(html).toContain('aria-valuemin="200"')
    expect(html).toContain('aria-valuemax="560"')
    expect(html).toContain('tabindex="0"')
  })
})

describe('panes with a resize key', () => {
  const render = (props: Record<string, unknown>) => renderToStaticMarkup(createElement(Panes, { detail: 'D', ...props } as never))
  test('without a key the panes are as the design draws them: no handle, no width', () => {
    const html = render({ list: 'L', side: 'S' })
    expect(html).not.toContain('role="separator"')
    expect(html).not.toContain('--list-w')
  })
  test('with a key the list and the details each get a handle, and the place keeps its own widths until one is chosen', () => {
    const html = render({ list: 'L', side: 'S', resizeKey: 'tasks' })
    expect(html.match(/role="separator"/g)?.length).toBe(2)
    expect(html).not.toContain('--list-w')
    expect(html).not.toContain('--side-w')
  })
  test('a place with no list has only the details handle', () => {
    const html = render({ side: 'S', resizeKey: 'notes' })
    expect(html.match(/role="separator"/g)?.length).toBe(1)
    expect(html).toContain('hq-split-side')
  })
})
