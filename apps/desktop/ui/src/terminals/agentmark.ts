// The small mark of an agent in a row: Claude keeps its crab, every other agent a badge with its own
// letter and colour, an agent nobody recognises a neutral dot. Never another agent's face. Shared by
// the sidebar and the Overview so both say the same thing.
import { agentLook } from './agents'

export function agentMark(doc: Document, kind: string | null | undefined, helper: boolean): HTMLElement {
  const look = agentLook(kind)
  if (look.id === 'claude') {
    const crab = doc.createElement('span')
    crab.className = helper ? 'crab helper' : 'crab'
    return crab
  }
  const badge = doc.createElement('span')
  badge.className = helper ? 'abadge helper' : 'abadge'
  badge.textContent = look.letter
  badge.style.setProperty('--abadge', look.color)
  return badge
}
