// Which coding agent a row is, and how it is drawn. One table, so the Agents list, the Helpers
// list and the tooltips all say the same thing. The host sends the kind it read from the process
// list (`claude`, `antigravity`, ...) or the name a helper was started as (`agy`, `claude-code`),
// so every spelling is folded to one id first. A kind not in the table gets a neutral mark and its
// own name, never another agent's face.

import { t as say } from '../../../../hq-web/src/strings'

export interface AgentLook {
  /** The id every spelling folds to. */
  id: string
  /** How a person says it. */
  name: string
  /** One or two letters on the badge. */
  letter: string
  /** Badge colour (a mid tone that reads on the dark sidebar). */
  color: string
}

const LOOKS: AgentLook[] = [
  { id: 'claude', name: 'Claude Code', letter: 'C', color: '#cf7051' },
  { id: 'codex', name: 'Codex', letter: 'Cx', color: '#6c8f86' },
  { id: 'antigravity', name: 'Antigravity', letter: 'A', color: '#7c8fe0' },
  { id: 'cursor', name: 'Cursor', letter: 'Cu', color: '#9a9a9f' },
  { id: 'copilot', name: 'Copilot', letter: 'Cp', color: '#8a6fd1' },
  { id: 'opencode', name: 'OpenCode', letter: 'O', color: '#5aa5a0' },
  { id: 'gemini', name: 'Gemini CLI', letter: 'G', color: '#5b8def' },
  { id: 'pi', name: 'Pi', letter: 'π', color: '#d0a24f' },
  { id: 'hermes', name: 'Hermes', letter: 'H', color: '#c77ba0' },
  { id: 'aider', name: 'Aider', letter: 'Ai', color: '#7fb069' },
  { id: 'kimi', name: 'Kimi', letter: 'K', color: '#58a6c8' },
  { id: 'qwen', name: 'Qwen', letter: 'Q', color: '#9b7fd1' },
]

const ALIASES: Record<string, string> = {
  'claude-code': 'claude',
  agy: 'antigravity',
  'cursor-agent': 'cursor',
  'github-copilot': 'copilot',
  'gemini-cli': 'gemini',
}

const NEUTRAL: AgentLook = { id: '', name: say('term_agent_word'), letter: '·', color: '#6b6c70' }

/** The look for an agent kind, in any spelling the host uses. Unknown or missing: neutral. */
export function agentLook(kind: string | null | undefined): AgentLook {
  const raw = (kind ?? '').trim().toLowerCase()
  if (!raw) return NEUTRAL
  const id = ALIASES[raw] ?? raw
  const known = LOOKS.find((l) => l.id === id)
  if (known) return known
  // A kind this table has not met: say its own name, in the neutral colour.
  const name = raw.length > 24 ? raw.slice(0, 24) : raw
  return { ...NEUTRAL, name: name.charAt(0).toUpperCase() + name.slice(1) }
}

/** What a row's state reads as in a tooltip. `unknown` is an agent the host has no rules for: it
 * is running, and nothing more is claimed. */
export function needWords(need: string): string {
  switch (need) {
    case 'working':
      return say('term_state_working')
    case 'blocked':
      return say('term_state_needs')
    case 'done':
      return say('term_state_done')
    case 'unknown':
      return say('term_state_not_read')
    default:
      return say('term_state_idle')
  }
}
