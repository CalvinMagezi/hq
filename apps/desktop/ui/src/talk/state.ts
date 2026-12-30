// One talk as the window shows it, built from what the app tells. No DOM here.
import type { Came, Card, Ended, Plan, Shown, Slip } from './types'

export interface Job {
  id: string
  words: string
  came: Came | 'working'
}

export interface Line {
  who: 'owner' | 'hq'
  text: string
}

export interface Talk {
  phase: 'opening' | 'on' | 'closing' | 'over'
  state: 'listening' | 'thinking' | 'speaking'
  muted: boolean
  offRecord: boolean
  level: number
  lines: Line[]
  /** What the person is saying now. */
  partial: string
  /** What HQ is saying now. */
  saying: string
  looking: string
  jobs: Job[]
  /** What waits for the person and came up in this talk. */
  cards: Card[]
  /** Those that waited before and were not named. */
  older: number
  /** Whether a plan is being thought through, and its notes. */
  planning: boolean
  plan: Plan
  slip: Slip | null
  how: Ended | null
}

export function newTalk(): Talk {
  return {
    phase: 'opening',
    state: 'listening',
    muted: false,
    offRecord: false,
    level: 0,
    lines: [],
    partial: '',
    saying: '',
    looking: '',
    jobs: [],
    cards: [],
    older: 0,
    planning: false,
    plan: { about: '', goal: '', decided: [], steps: [], open: [] },
    slip: null,
    how: null,
  }
}

const join = (a: string, b: string) => [a, b].filter(Boolean).join(' ')

export function apply(talk: Talk, shown: Shown): Talk {
  switch (shown.show) {
    case 'ready':
      return { ...talk, phase: 'on' }
    case 'state':
      // An answer nobody heard any of leaves no line, so what was being said goes with it.
      return { ...talk, state: shown.state, saying: shown.state === 'speaking' ? talk.saying : '', level: 0 }
    case 'partial':
      return { ...talk, partial: shown.text, slip: null }
    case 'level':
      return { ...talk, level: shown.value }
    case 'line': {
      const line = { who: shown.who, text: shown.text }
      const lines = [...talk.lines, line]
      return shown.who === 'owner' ? { ...talk, lines, partial: '', looking: '' } : { ...talk, lines, saying: '', looking: '' }
    }
    case 'saying':
      return { ...talk, saying: join(talk.saying, shown.text) }
    case 'looking':
      return { ...talk, looking: shown.words }
    case 'handed':
      return { ...talk, jobs: [...talk.jobs, { ...shown.job, came: 'working' }] }
    case 'dropped':
      return { ...talk, jobs: talk.jobs.filter((j) => j.id !== shown.job) }
    case 'news':
      return { ...talk, jobs: talk.jobs.map((j) => (j.id === shown.job ? { ...j, came: shown.came } : j)) }
    case 'waiting': {
      const cards = shown.cards.filter((c) => c.new || shown.named.includes(c.id))
      return { ...talk, cards, older: shown.cards.length - cards.length }
    }
    case 'muted':
      return { ...talk, muted: shown.on, level: 0 }
    case 'off_record':
      return { ...talk, offRecord: shown.on }
    case 'plan':
      return { ...talk, planning: shown.on, plan: shown.plan }
    case 'note':
      return { ...talk, slip: shown.note }
    case 'closing':
      return { ...talk, phase: 'closing', partial: '', level: 0 }
    case 'ended':
      return { ...talk, phase: 'over', how: shown.how, saying: '', partial: '' }
    case 'waited':
      return talk
  }
}

const MB = 1_000_000

export function size(bytes: number): string {
  return `${Math.max(1, Math.round(bytes / MB))} MB`
}

export function percent(have: { total: number; fetched: number }): number {
  return have.total === 0 ? 0 : Math.floor((have.fetched / have.total) * 100)
}

export function seconds(ms: number): string {
  return (ms / 1000).toFixed(1)
}
