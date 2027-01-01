// The owner's notes and tasks as points and lines, as `GET /api/graph` sends them
// (`hq_db::vault_graph`): nodes and edges are tuples to keep a few thousand of them small.

import { hqJson } from './hqAuth'

export const NOTE = 0
export const TASK = 1
export const LIST = 2

/** An edge from a task to the list it is in: drawn fainter than a real link. */
export const IN_LIST = 3

/** `[kind, id, title, group, done]`. `id` is a note's path, a task's id or a list's id. */
export type RawNode = [number, string, string, number, number]
/** `[from, to, kind]`. */
export type RawEdge = [number, number, number]

export interface GraphData {
  ready: boolean
  groups: string[]
  nodes: RawNode[]
  edges: RawEdge[]
}

export const fetchGraph = (finished: boolean) => hqJson<GraphData>(`/api/graph${finished ? '?finished=1' : ''}`)

/** What each node is joined to, by index. */
export function neighbours(data: GraphData): number[][] {
  const out: number[][] = data.nodes.map(() => [])
  for (const [a, b] of data.edges) {
    out[a]?.push(b)
    out[b]?.push(a)
  }
  return out
}

/** The nodes of the shown kinds. A list is there for its tasks, so it follows them. */
export function shownMask(data: GraphData, notes: boolean, tasks: boolean): Uint8Array {
  const mask = new Uint8Array(data.nodes.length)
  data.nodes.forEach(([kind], i) => {
    mask[i] = (kind === NOTE ? notes : tasks) ? 1 : 0
  })
  return mask
}

/** Titles that hold every word of `query`, shortest first, so the closest match leads. */
export function findNodes(data: GraphData, query: string, mask: Uint8Array, limit = 8): number[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean)
  if (words.length === 0) return []
  const hits: number[] = []
  data.nodes.forEach((n, i) => {
    if (!mask[i]) return
    const title = n[2].toLowerCase()
    if (words.every((w) => title.includes(w))) hits.push(i)
  })
  return hits.sort((a, b) => data.nodes[a][2].length - data.nodes[b][2].length).slice(0, limit)
}
