import { describe, expect, test } from 'bun:test'
import { findNodes, neighbours, shownMask, type GraphData, type RawEdge, type RawNode } from './graphData'
import { carried, fit, hit, outrun, radius, toScreen, toWorld, zoomAt } from './graphDraw'
import { layout, SETTLE_PASSES } from './graphLayout'
import { keepPlace, takePlace } from './graphPlace'

/** A made-up vault: `n` notes in `folders` folders, each linked to one earlier note. */
function sample(n: number, folders = 5): GraphData {
  const nodes: RawNode[] = Array.from({ length: n }, (_, i) => [0, `Notebooks/F${i % folders}/n${i}.md`, `Note ${i}`, i % folders, 0])
  const edges: RawEdge[] = Array.from({ length: n - 1 }, (_, i) => [i + 1, Math.floor((i + 1) / 3), 0])
  return { ready: true, groups: Array.from({ length: folders }, (_, i) => `F${i}`), nodes, edges }
}

const settleAll = (l: ReturnType<typeof layout>) => {
  while (l.settle(10));
}

describe('graph layout', () => {
  test('gives the same picture every time, with no two points on one spot', () => {
    const data = sample(400)
    const [a, b] = [layout(data), layout(data)]
    settleAll(a)
    settleAll(b)
    expect([...a.pos]).toEqual([...b.pos])
    expect(a.pos.every(Number.isFinite)).toBe(true)
    const spots = new Set(data.nodes.map((_, i) => `${a.pos[i * 2].toFixed(1)},${a.pos[i * 2 + 1].toFixed(1)}`))
    expect(spots.size).toBe(400)
  })

  test('packs folders apart before it settles', () => {
    const { discs } = layout(sample(300, 12))
    expect(discs.length).toBe(12)
    for (const a of discs) {
      for (const b of discs) {
        if (a !== b) expect(Math.hypot(a.x - b.x, a.y - b.y)).toBeGreaterThanOrEqual(a.r + b.r - 0.01)
      }
    }
  })

  test('stops: once settled nothing moves again', () => {
    const l = layout(sample(50))
    expect(l.settle(SETTLE_PASSES)).toBe(false)
    const before = [...l.pos]
    expect(l.settle(SETTLE_PASSES)).toBe(false)
    expect([...l.pos]).toEqual(before)
  })

  test('brings linked points closer than unlinked ones', () => {
    const data = sample(200)
    const l = layout(data)
    settleAll(l)
    const dist = (a: number, b: number) => Math.hypot(l.pos[a * 2] - l.pos[b * 2], l.pos[a * 2 + 1] - l.pos[b * 2 + 1])
    const mean = (pairs: [number, number][]) => pairs.reduce((s, [a, b]) => s + dist(a, b), 0) / pairs.length
    const linked = mean(data.edges.map(([a, b]) => [a, b]))
    const any = mean(data.nodes.map((_, i) => [i, (i * 97 + 13) % 200]))
    expect(linked).toBeLessThan(any / 2)
  })

  test('handles an empty graph', () => {
    const l = layout({ ready: true, groups: [], nodes: [], edges: [] })
    settleAll(l)
    expect(l.discs).toEqual([])
    expect(fit(l, new Uint8Array(0), { w: 100, h: 100 })).toEqual({ x: 0, y: 0, k: 1 })
  })
})

describe('graph camera and search', () => {
  const size = { w: 400, h: 300 }

  test('zooming keeps the point under the finger where it is', () => {
    const cam = { x: 10, y: -5, k: 1 }
    const before = toWorld(cam, size, 50, 60)
    const [x, y] = toScreen(zoomAt(cam, size, 50, 60, 3), size, before[0], before[1])
    expect(x).toBeCloseTo(50)
    expect(y).toBeCloseTo(60)
  })

  test('a tap finds the point under it, and only a shown one', () => {
    const data = sample(30)
    const l = layout(data)
    settleAll(l)
    const all = shownMask(data, true, true)
    const cam = { x: l.pos[14], y: l.pos[15], k: 4 }
    expect(hit(l, all, cam, size, 200, 150)).toBe(7)
    expect(hit(l, shownMask(data, false, true), cam, size, 200, 150)).toBe(-1)
    expect(radius(100, 1)).toBeGreaterThan(radius(1, 1))
  })

  test('fit shows every point', () => {
    const data = sample(300)
    const l = layout(data)
    settleAll(l)
    const mask = shownMask(data, true, true)
    const cam = fit(l, mask, size)
    for (let i = 0; i < 300; i++) {
      const [x, y] = toScreen(cam, size, l.pos[i * 2], l.pos[i * 2 + 1])
      expect(x >= 0 && x <= size.w && y >= 0 && y <= size.h).toBe(true)
    }
  })

  test('a picture carried along a drag puts each point where a fresh one would', () => {
    const size = { w: 360, h: 600 }
    const was = { x: 10, y: -20, k: 0.5 }
    const now = { x: 40, y: 5, k: 0.8 }
    const to = carried(was, now, size)
    const [ox, oy] = toScreen(was, size, 123, -45)
    const [nx, ny] = toScreen(now, size, 123, -45)
    expect(to.x + ox * to.scale).toBeCloseTo(nx, 6)
    expect(to.y + oy * to.scale).toBeCloseTo(ny, 6)
    expect(outrun(was, { ...was, x: was.x + 100 }, size)).toBe(false)
    expect(outrun(was, { ...was, x: was.x + 600 }, size)).toBe(true)
    expect(outrun(was, { ...was, k: was.k * 3 }, size)).toBe(true)
  })

  test('find needs every word, shortest title first', () => {
    const data = sample(30)
    expect(findNodes(data, 'note 1', shownMask(data, true, true)).map((i) => data.nodes[i][2])[0]).toBe('Note 1')
    expect(findNodes(data, '  ', shownMask(data, true, true))).toEqual([])
    expect(findNodes(data, 'note', shownMask(data, false, true))).toEqual([])
    expect(neighbours(data)[0]).toContain(1)
  })

  test('the place left behind comes back for a few minutes only', () => {
    const store = new Map<string, string>()
    const was = globalThis.window
    globalThis.window = { localStorage: { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v) } } as never
    try {
      keepPlace({ id: 'a', cam: { x: 1, y: 2, k: 3 } }, 1000)
      expect(takePlace(2000)).toEqual({ id: 'a', cam: { x: 1, y: 2, k: 3 } })
      expect(takePlace(1000 + 11 * 60_000)).toBeNull()
      store.set('hq-graph-place', 'not json')
      expect(takePlace(2000)).toBeNull()
    } finally {
      globalThis.window = was
    }
  })
})
