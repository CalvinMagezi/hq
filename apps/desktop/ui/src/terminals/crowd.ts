// Spots a folder where more than one agent works at once, so the sidebar can say so. Pure: it reads
// what the last look found (each pane's agent and folder, the helpers and theirs) and nothing else.
// It only informs; two agents in one folder is often what the person wants.
import { t as say } from '../../../../hq-web/src/strings'
import { agentLook } from './agents'
import { spaceTitle } from './format'
import { panesOf } from './tree'
import type { View } from './types'

interface Worker {
  space?: string
  label: string
  working: boolean
}

const trimmed = (cwd: string): string => (cwd.length > 1 ? cwd.replace(/\/+$/, '') : cwd)

/** For each space, who else shares its folder with agents at work, by space id. A folder counts when
 * two or more live agents (in terminals or helpers) stand in it and at least one of them is working. */
export function crowded(v: View): Map<string, string[]> {
  const byFolder = new Map<string, Worker[]>()
  const add = (cwd: string, w: Worker): void => {
    if (!cwd) return
    const key = trimmed(cwd)
    byFolder.set(key, [...(byFolder.get(key) ?? []), w])
  }
  for (const space of v.layout.spaces) {
    for (const tab of space.tabs) {
      for (const id of panesOf(tab.root)) {
        const info = v.panes[id]
        if (!info?.agent || info.need === 'exited') continue
        add(info.cwd || space.folder, { space: space.id, label: say('term_helper_in', { agent: agentLook(info.agent).name, space: spaceTitle(space) }), working: info.need === 'working' })
      }
    }
  }
  for (const h of v.helpers ?? []) {
    if (h.need === 'exited') continue
    const label = h.meta?.label?.trim() || h.title.trim() || h.name
    add(h.cwd, { label: say('term_helper_hq', { name: label }), working: h.need === 'working' })
  }
  const out = new Map<string, string[]>()
  for (const workers of byFolder.values()) {
    if (workers.length < 2 || !workers.some((w) => w.working)) continue
    for (const w of workers) {
      if (w.space) out.set(w.space, workers.map((x) => x.label))
    }
  }
  return out
}
