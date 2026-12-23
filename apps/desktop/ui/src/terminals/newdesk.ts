// The "New desk" modal over the Terminals stage: picks an installed coding agent, takes the job
// description, prefills a safe hq/<slug> branch name, and asks Rust to create a git worktree and
// open a new tab running that agent. Everything is built with DOM nodes and textContent.
import { plainError } from '../plainError'
import { agentMark } from './agentmark'
import { spaceTitle } from './format'
import { icon } from './icons'
import type { Action, InstalledAgent, Space } from './types'

export const BRANCH_PREFIX = 'hq/'
export const BRANCH_MAX_LEN = 40

const FORBIDDEN_BRANCH = /[\s\x00-\x1f\x7f~^:?*[\\]/

export interface DeskDraft {
  agent: string
  job: string
  branch: string
}

export interface NewDeskOptions {
  host: HTMLElement
  space: Space
  branch: string | null
  agents: InstalledAgent[]
  submit: (action: Extract<Action, { type: 'new_desk' }>) => Promise<void>
  onClose?: () => void
}

/** Prefills `hq/<kebab>` from the first words of `job`, capped at `BRANCH_MAX_LEN` characters. */
export function branchFromJob(job: string): string {
  const words = job
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, ' ')
    .trim()
    .split(/\s+/)
    .filter(Boolean)
  if (words.length === 0) return ''
  const limit = BRANCH_MAX_LEN - BRANCH_PREFIX.length
  let slug = ''
  for (const word of words) {
    const next = slug ? `${slug}-${word}` : word
    if (next.length > limit) {
      if (!slug) slug = word.slice(0, limit)
      break
    }
    slug = next
  }
  return slug ? `${BRANCH_PREFIX}${slug}` : ''
}

/** Client-side check before calling Rust; Rust runs the authoritative validation. */
export function validateDeskDraft(draft: DeskDraft): string | null {
  if (!draft.agent.trim()) return 'Pick an agent for this helper.'
  if (!draft.job.trim()) return 'Describe the job before starting the helper.'
  return validateBranchName(draft.branch.trim())
}

/** Checks that a branch name has no spaces, option prefix, traversal, or forbidden git characters. */
export function validateBranchName(branch: string): string | null {
  if (!branch) return 'Enter a branch name.'
  if (branch.startsWith('-')) return 'Branch name cannot start with a dash.'
  if (branch.includes('..')) return 'Branch name cannot contain "..".'
  if (branch.endsWith('.lock')) return 'Branch name cannot end with ".lock".'
  if (branch.startsWith('/') || branch.endsWith('/') || branch.includes('//')) {
    return 'Branch name cannot start, end, or repeat slashes.'
  }
  if (branch.startsWith('.') || branch.endsWith('.') || branch === '@' || branch.includes('@{')) {
    return 'Use letters, numbers, dashes or slashes in the branch name.'
  }
  if (FORBIDDEN_BRANCH.test(branch)) return 'Branch name cannot contain spaces or special git characters.'
  return null
}

/** Opens the New desk modal over `opts.host`. Only one modal is open at a time. */
export function openNewDesk(doc: Document, opts: NewDeskOptions): { close(): void } {
  const mount = opts.host.parentElement ?? opts.host
  mount.querySelector('.nd-backdrop')?.remove()

  let selectedAgent = opts.agents[0]?.id ?? ''
  let branchEdited = false
  let submitting = false

  const backdrop = el(doc, 'div', 'nd-backdrop')
  const dialog = el(doc, 'div', 'nd-dialog')
  dialog.setAttribute('role', 'dialog')
  dialog.setAttribute('aria-modal', 'true')
  dialog.setAttribute('aria-labelledby', 'nd-title')
  backdrop.append(dialog)

  const header = buildHeader(doc, spaceTitle(opts.space), () => close())
  const chips = buildAgentChips(doc, opts.agents, selectedAgent, (id) => {
    selectedAgent = id
    errorEl.textContent = ''
  })
  const jobArea = buildJobField(doc)
  const branchRow = buildBranchField(doc)
  const note = el(
    doc,
    'p',
    'nd-note',
    `Starts from ${opts.branch || 'HEAD'} in its own worktree.`,
  )
  const errorEl = el(doc, 'p', 'nd-error error')
  errorEl.setAttribute('role', 'alert')

  const footer = buildFooter(doc, opts.agents.length === 0, () => close(), () => void handleSubmit())
  dialog.append(header, chips.wrap, jobArea.wrap, branchRow.wrap, note, errorEl, footer.wrap)

  jobArea.input.addEventListener('input', () => {
    errorEl.textContent = ''
    if (!branchEdited) branchRow.input.value = branchFromJob(jobArea.input.value)
  })
  branchRow.input.addEventListener('input', () => {
    errorEl.textContent = ''
    branchEdited = branchRow.input.value.trim().length > 0
  })

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key === 'Escape') {
      e.preventDefault()
      e.stopPropagation()
      close()
    } else if ((e.metaKey || e.ctrlKey) && e.key === 'Enter') {
      e.preventDefault()
      e.stopPropagation()
      void handleSubmit()
    }
  }
  backdrop.addEventListener('click', (e) => {
    if (e.target === backdrop) close()
  })
  doc.addEventListener('keydown', onKeyDown, true)

  async function handleSubmit(): Promise<void> {
    if (submitting) return
    const draft: DeskDraft = {
      agent: selectedAgent,
      job: jobArea.input.value.trim(),
      branch: branchRow.input.value.trim(),
    }
    const problem = validateDeskDraft(draft)
    if (problem) {
      errorEl.textContent = problem
      return
    }
    submitting = true
    footer.submit.disabled = true
    errorEl.textContent = ''
    try {
      await opts.submit({ type: 'new_desk', space: opts.space.id, ...draft })
      close()
    } catch (e) {
      errorEl.textContent = plainError(e)
      submitting = false
      footer.submit.disabled = false
    }
  }

  function close(): void {
    doc.removeEventListener('keydown', onKeyDown, true)
    backdrop.remove()
    opts.onClose?.()
  }

  mount.append(backdrop)
  jobArea.input.focus()
  return { close }
}

function el<K extends keyof HTMLElementTagNameMap>(
  doc: Document,
  tag: K,
  className = '',
  text = '',
): HTMLElementTagNameMap[K] {
  const node = doc.createElement(tag)
  if (className) node.className = className
  if (text) node.textContent = text
  return node
}

function buildHeader(doc: Document, floorName: string, onClose: () => void): HTMLElement {
  const head = el(doc, 'div', 'nd-head')
  const titleWrap = el(doc, 'div', 'nd-title-wrap')
  const title = el(doc, 'h2', 'nd-title', `New helper on ${floorName}`)
  title.id = 'nd-title'
  titleWrap.append(icon(doc, 'desk', 18), title)
  const esc = el(doc, 'button', 'nd-esc', 'esc')
  esc.type = 'button'
  esc.setAttribute('aria-label', 'Cancel')
  esc.addEventListener('click', onClose)
  head.append(titleWrap, esc)
  return head
}

function buildAgentChips(
  doc: Document,
  agents: InstalledAgent[],
  initialId: string,
  onPick: (id: string) => void,
): { wrap: HTMLElement } {
  const wrap = el(doc, 'div', 'nd-field')
  wrap.append(el(doc, 'div', 'nd-label', 'Who works here'))
  if (agents.length === 0) {
    wrap.append(el(doc, 'p', 'nd-empty', 'No coding agents were found on this computer.'))
    return { wrap }
  }
  const row = el(doc, 'div', 'nd-chips')
  row.setAttribute('role', 'radiogroup')
  row.setAttribute('aria-label', 'Who works here')
  const buttons: HTMLButtonElement[] = []
  for (const agent of agents) {
    const btn = el(doc, 'button', agent.id === initialId ? 'nd-chip on' : 'nd-chip')
    btn.type = 'button'
    btn.setAttribute('role', 'radio')
    btn.setAttribute('aria-checked', String(agent.id === initialId))
    btn.append(agentMark(doc, agent.id, false), el(doc, 'span', '', agent.name))
    btn.addEventListener('click', () => {
      for (const other of buttons) {
        const active = other === btn
        other.classList.toggle('on', active)
        other.setAttribute('aria-checked', String(active))
      }
      onPick(agent.id)
    })
    buttons.push(btn)
    row.append(btn)
  }
  wrap.append(row)
  return { wrap }
}

function buildJobField(doc: Document): { wrap: HTMLElement; input: HTMLTextAreaElement } {
  const wrap = el(doc, 'label', 'nd-field')
  wrap.append(el(doc, 'span', 'nd-label', 'The job'))
  const input = el(doc, 'textarea', 'nd-textarea')
  input.rows = 3
  input.required = true
  input.placeholder = 'Describe what this helper should do'
  wrap.append(input)
  return { wrap, input }
}

function buildBranchField(doc: Document): { wrap: HTMLElement; input: HTMLInputElement } {
  const wrap = el(doc, 'label', 'nd-field')
  wrap.append(el(doc, 'span', 'nd-label', 'Branch'))
  const box = el(doc, 'span', 'nd-input-wrap')
  const input = el(doc, 'input', 'nd-input')
  input.type = 'text'
  input.spellcheck = false
  input.autocomplete = 'off'
  input.placeholder = 'hq/short-task-name'
  box.append(icon(doc, 'branch', 14), input)
  wrap.append(box)
  return { wrap, input }
}

function buildFooter(
  doc: Document,
  disabled: boolean,
  onCancel: () => void,
  onSubmit: () => void,
): { wrap: HTMLElement; submit: HTMLButtonElement } {
  const wrap = el(doc, 'div', 'nd-foot')
  const cancel = el(doc, 'button', 'nd-cancel', 'Cancel')
  cancel.type = 'button'
  cancel.addEventListener('click', onCancel)
  const submit = el(doc, 'button', 'nd-submit')
  submit.type = 'button'
  submit.disabled = disabled
  submit.append(el(doc, 'span', '', 'Start the helper'), el(doc, 'kbd', 'nd-kbd', '⌘↵'))
  submit.addEventListener('click', onSubmit)
  wrap.append(cancel, submit)
  return { wrap, submit }
}
