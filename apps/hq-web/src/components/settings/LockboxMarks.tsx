import { Bot, Download, Eye, KeyRound, Minus, Plus, Send, type LucideIcon } from 'lucide-react'
import type { Shown } from '~/lib/lockboxLevels'
import { t, type StringKey } from '~/strings'

/** A tool's own ground, under white letters in both themes. */
const TOOL_GROUND: Record<string, string> = {
  google: 'var(--tool-google)',
  todoist: 'var(--tool-todoist)',
  notion: 'var(--tool-notion)',
  linear: 'var(--tool-linear)',
  canva: 'var(--tool-canva)',
  supabase: 'var(--tool-supabase)',
  github: 'var(--tool-github)',
  trello: 'var(--tool-trello)',
}
const APP_GROUND: [RegExp, string, string?][] = [
  [/claude/i, 'var(--app-claude)'],
  [/chatgpt|openai/i, 'var(--app-chatgpt)', 'GPT'],
  [/gemini/i, 'var(--brand-indigo)'],
]

/** The square that stands for a tool: its first letter, or a sign for a key and for "another". */
export function ToolMark({ label, kind }: { label: string; kind?: 'key' | 'more' }) {
  const Sign = kind === 'key' ? KeyRound : kind === 'more' ? Plus : null
  return (
    <span className="lb-tile" aria-hidden="true" style={Sign ? undefined : { background: TOOL_GROUND[label.toLowerCase().match(/[a-z]+/)?.[0] ?? ''], color: '#fff' }}>
      {Sign ? <Sign className="a-ic" /> : label.trim().charAt(0).toUpperCase()}
    </span>
  )
}

/** The round that stands for HQ, an app or the helpers. */
export function AgentMark({ name, kind }: { name: string; kind: 'hq' | 'connection' | 'key' | 'helpers' }) {
  if (kind === 'hq') {
    return <img className="a-av" src="/icons/hq-icon-192.png" alt="" />
  }
  if (kind === 'helpers') {
    return <span className="a-av" aria-hidden="true"><Bot className="a-ic" /></span>
  }
  const [, ground, short] = APP_GROUND.find(([word]) => word.test(name)) ?? []
  return (
    <span className="a-av lb-agent" aria-hidden="true" style={ground ? { background: ground, color: '#fff' } : undefined}>
      {short ?? name.trim().charAt(0).toUpperCase()}
    </span>
  )
}

export const LEVEL_ICON: Record<Shown, LucideIcon> = { off: Minus, read: Eye, change: Download, act: Send, unset: Minus }
export const LEVEL_WORD: Record<Shown, StringKey> = {
  off: 'lockbox_level_off',
  read: 'lockbox_level_read',
  change: 'lockbox_level_change',
  act: 'lockbox_level_act',
  unset: 'lockbox_level_unset',
}
export const LEVEL_TONE: Record<Shown, string> = { off: 'lb-off', read: 'lb-look', change: 'lb-save', act: 'lb-act', unset: 'lb-off' }

/** One agent's level for one tool, and the way to change it. */
export function LevelChip({ level, who, name, disabled, until, onPress }: { level: Shown; who: string; name: string; disabled: boolean; until?: string; onPress: () => void }) {
  const Icon = LEVEL_ICON[level]
  const word = until ? t('lockbox_level_until', { level: t(LEVEL_WORD[level]), when: until }) : t(LEVEL_WORD[level])
  return (
    <button type="button" className={`lb-level ${LEVEL_TONE[level]}`} disabled={disabled} aria-label={t('lockbox_level_change_one', { who, name, level: word })} onClick={onPress}>
      <Icon className="a-ic" aria-hidden="true" />
      {word}
    </button>
  )
}
