// Where each point of the graph sits. It is made to be cheap on the phone that often both serves
// and draws it, and to give the same picture every time:
//
// 1. Each folder or task list is a disc of its own, its best-connected points in the middle, and
//    the discs are packed without overlap. This alone is a readable picture, drawn at once.
// 2. A short, bounded settle then pulls linked points together and pushes crowded ones apart.
//    A grid keeps the pushing to near neighbours, so a pass is linear in the number of points.
//    When the passes are done nothing runs at all.

import type { GraphData } from './graphData'

/** The distance two joined points rest at. */
export const REST = 28
export const SETTLE_PASSES = 90
const GOLDEN = Math.PI * (3 - Math.sqrt(5))
const SPACING = REST * 0.75
/** The most neighbours one point is pushed by in a pass, so a pile of points stays cheap. */
const NEAR_LIMIT = 24

export interface Disc {
  group: number
  x: number
  y: number
  r: number
  size: number
}

export interface Layout {
  /** `x, y` pairs in node order. */
  pos: Float32Array
  degree: Uint16Array
  discs: Disc[]
  /** Runs up to `passes` more settling passes. Returns false once the picture is at rest. */
  settle: (passes: number) => boolean
}

/** Places discs, biggest first, each at the first free spot on a spiral out from the middle. */
function pack(sizes: { group: number; size: number }[]): Disc[] {
  const placed: Disc[] = []
  let last = 0
  for (const { group, size } of [...sizes].sort((a, b) => b.size - a.size || a.group - b.group)) {
    const r = SPACING * Math.sqrt(size) + REST / 2
    // The next disc starts a couple of turns back from where the last one fitted, to fill gaps
    // without walking the whole spiral again.
    for (let turn = Math.max(0, last - 4 * Math.PI); ; ) {
      const dist = turn * REST * 0.4
      const x = dist * Math.cos(turn)
      const y = dist * Math.sin(turn)
      if (placed.every((d) => (d.x - x) ** 2 + (d.y - y) ** 2 >= (d.r + r) ** 2)) {
        placed.push({ group, x, y, r, size })
        last = turn
        break
      }
      // Steps of about the same length however far out.
      turn += REST / Math.max(REST * 2, dist)
    }
  }
  return placed
}

export function layout(data: GraphData): Layout {
  const n = data.nodes.length
  const pos = new Float32Array(n * 2)
  const degree = new Uint16Array(n)
  for (const [a, b] of data.edges) {
    degree[a]++
    degree[b]++
  }

  const members: number[][] = data.groups.map(() => [])
  data.nodes.forEach((node, i) => members[node[3]]?.push(i))
  const discs = pack(members.map((m, group) => ({ group, size: m.length })).filter((d) => d.size > 0))
  const home = new Float32Array(n * 2)
  for (const disc of discs) {
    members[disc.group]
      .sort((a, b) => degree[b] - degree[a] || a - b)
      .forEach((i, k) => {
        const dist = SPACING * Math.sqrt(k)
        pos[i * 2] = disc.x + dist * Math.cos(k * GOLDEN)
        pos[i * 2 + 1] = disc.y + dist * Math.sin(k * GOLDEN)
        home[i * 2] = disc.x
        home[i * 2 + 1] = disc.y
      })
  }

  let done = 0
  const move = new Float32Array(n * 2)
  const cell = REST * 1.5

  function pass(heat: number) {
    move.fill(0)
    // Linked points draw together. A well-connected point gives way less, so a hub stays put.
    for (const [a, b] of data.edges) {
      const dx = pos[b * 2] - pos[a * 2]
      const dy = pos[b * 2 + 1] - pos[a * 2 + 1]
      const dist = Math.hypot(dx, dy) || 1
      const pull = ((dist - REST) / dist) * 0.12
      const wa = 1 / Math.sqrt(degree[a])
      const wb = 1 / Math.sqrt(degree[b])
      move[a * 2] += dx * pull * wa
      move[a * 2 + 1] += dy * pull * wa
      move[b * 2] -= dx * pull * wb
      move[b * 2 + 1] -= dy * pull * wb
    }
    // Crowded points push apart, looking only at the cells around each one.
    const grid = new Map<number, number[]>()
    const key = (cx: number, cy: number) => cx * 100003 + cy
    for (let i = 0; i < n; i++) {
      const k = key(Math.floor(pos[i * 2] / cell), Math.floor(pos[i * 2 + 1] / cell))
      const box = grid.get(k)
      if (box) box.push(i)
      else grid.set(k, [i])
    }
    for (let i = 0; i < n; i++) {
      const x = pos[i * 2]
      const y = pos[i * 2 + 1]
      const cx = Math.floor(x / cell)
      const cy = Math.floor(y / cell)
      let seen = 0
      for (let ox = -1; ox <= 1 && seen < NEAR_LIMIT; ox++) {
        for (let oy = -1; oy <= 1 && seen < NEAR_LIMIT; oy++) {
          const box = grid.get(key(cx + ox, cy + oy))
          if (!box) continue
          for (let j = 0; j < box.length && seen < NEAR_LIMIT; j++) {
            const other = box[j]
            if (other === i) continue
            let dx = x - pos[other * 2]
            let dy = y - pos[other * 2 + 1]
            let d2 = dx * dx + dy * dy
            if (d2 >= cell * cell) continue
            if (d2 < 0.01) {
              // Two points on one spot part in a direction set by their order.
              dx = Math.cos(i * GOLDEN)
              dy = Math.sin(i * GOLDEN)
              d2 = 1
            }
            const push = ((cell * cell - d2) / (cell * cell)) * (REST * 0.22)
            const dist = Math.sqrt(d2)
            move[i * 2] += (dx / dist) * push
            move[i * 2 + 1] += (dy / dist) * push
            seen++
          }
        }
      }
      // A light pull home keeps folders and lists recognisable; points with no links feel only this.
      move[i * 2] += (home[i * 2] - x) * 0.012
      move[i * 2 + 1] += (home[i * 2 + 1] - y) * 0.012
    }
    const limit = REST * heat
    for (let i = 0; i < n * 2; i++) {
      pos[i] += Math.max(-limit, Math.min(limit, move[i]))
    }
  }

  return {
    pos,
    degree,
    discs,
    settle(passes: number) {
      for (let k = 0; k < passes && done < SETTLE_PASSES; k++, done++) pass(1 - done / SETTLE_PASSES)
      return done < SETTLE_PASSES
    },
  }
}
