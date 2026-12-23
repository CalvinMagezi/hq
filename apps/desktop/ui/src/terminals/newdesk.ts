// The New helper form over the Terminals stage: picks an installed coding agent, takes the job
// description, prefills a safe hq/<slug> branch name, and asks Rust to create a git worktree and
// open a new tab running that agent. Everything is built with DOM nodes and textContent.
import { t as say } from '../../../../hq-web/src/strings'
import { errorLine } from '../plainError'
import { agentMark } from './agentmark'
import { el } from './el'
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
  /** It did not start, and the form was already closed: the page says so instead. */
  failed: (why: string) => void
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
  if (!draft.agent.trim()) return say('term_pick_agent')
  if (!draft.job.trim()) return say('term_describe_first')
  return validateBranchName(draft.branch.trim())
}

/** Checks that a branch name has no spaces, option prefix, traversal, or forbidden git characters. */
export function validateBranchName(branch: string): string | null {
  if (!branch) return say('term_branch_enter')
  if (branch.startsWith('-')) return say('term_branch_dash')
  if (branch.includes('..')) return say('term_branch_dots')
  if (branch.endsWith('.lock')) return say('term_branch_lock')
  if (branch.startsWith('/') || branch.endsWith('/') || branch.includes('//')) {
    return say('term_branch_slashes')
  }
  if (branch.startsWith('.') || branch.endsWith('.') || branch === '@' || branch.includes('@{')) {
    return say('term_branch_chars')
  }
  if (FORBIDDEN_BRANCH.test(branch)) return say('term_branch_special')
  return null
}

/** Opens the New helper form over `opts.host`. The page closes the last one first. */
export function openNewDesk(doc: Document, opts: NewDeskOptions): { close(): void } {
  const mount = opts.host.parentElement ?? opts.host

  let selectedAgent = opts.agents[0]?.id ?? ''
  let branchEdited = false
  let submitting = false
  let closed = false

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
  const startsFrom = say('term_starts_from', { branch: opts.branch || 'HEAD' })
  const note = el(doc, 'p', 'nd-note', startsFrom)
  note.setAttribute('role', 'status')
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
    } else if (e.key === 'Tab') {
      e.preventDefault()
      e.stopPropagation()
      stepFocus(doc, dialog, e.shiftKey)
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
    setBusy(true)
    errorEl.textContent = ''
    try {
      await opts.submit({ type: 'new_desk', space: opts.space.id, ...draft })
      close()
    } catch (e) {
      if (closed) return opts.failed(errorLine(e))
      setBusy(false)
      errorEl.textContent = errorLine(e)
      jobArea.input.focus()
    }
  }

  /** The new folder is a full checkout, which takes a while on a large project: say so, and keep what is being
   * started from changing under it. Closing the form does not stop it, so the button no longer says Cancel. */
  function setBusy(busy: boolean): void {
    submitting = busy
    footer.submit.disabled = busy
    for (const field of [chips.wrap, jobArea.wrap, branchRow.wrap]) field.inert = busy
    dialog.setAttribute('aria-busy', String(busy))
    footer.cancel.textContent = say(busy ? 'term_close' : 'term_cancel')
    if (busy) {
      note.replaceChildren(el(doc, 'span', 'spin'), ` ${say('term_making_worktree')}`)
      footer.cancel.focus()
    } else note.textContent = startsFrom
  }

  function close(): void {
    if (closed) return
    closed = true
    doc.removeEventListener('keydown', onKeyDown, true)
    backdrop.remove()
    opts.onClose?.()
  }

  mount.append(backdrop)
  jobArea.input.focus()
  return { close }
}

/** Moves the keyboard to the next or previous control of the form, round and round: Tab must not walk out of it
 * into the terminal beneath. */
function stepFocus(doc: Document, dialog: HTMLElement, back: boolean): void {
  const stops = [...dialog.querySelectorAll<HTMLElement>('button, textarea, input')].filter(
    (n) => !(n as HTMLButtonElement).disabled && n.tabIndex >= 0 && !n.closest('[inert]'),
  )
  const at = stops.indexOf(doc.activeElement as HTMLElement)
  const next = at < 0 ? (back ? stops.length - 1 : 0) : (at + (back ? -1 : 1) + stops.length) % stops.length
  stops[next]?.focus()
}

function buildHeader(doc: Document, floorName: string, onClose: () => void): HTMLElement {
  const head = el(doc, 'div', 'nd-head')
  const titleWrap = el(doc, 'div', 'nd-title-wrap')
  const title = el(doc, 'h2', 'nd-title', say('term_new_helper_on', { title: floorName }))
  title.id = 'nd-title'
  titleWrap.append(icon(doc, 'desk', 18), title)
  const esc = el(doc, 'button', 'nd-esc', 'esc')
  esc.type = 'button'
  esc.setAttribute('aria-label', say('term_cancel'))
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
  wrap.append(el(doc, 'div', 'nd-label', say('term_who_works')))
  if (agents.length === 0) {
    wrap.append(el(doc, 'p', 'nd-empty', say('term_no_coding_agents')))
    return { wrap }
  }
  const row = el(doc, 'div', 'nd-chips')
  row.setAttribute('role', 'radiogroup')
  row.setAttribute('aria-label', say('term_who_works'))
  const buttons: HTMLButtonElement[] = []
  for (const agent of agents) {
    const btn = el(doc, 'button', agent.id === initialId ? 'nd-chip on' : 'nd-chip')
    btn.type = 'button'
    btn.setAttribute('role', 'radio')
    btn.setAttribute('aria-checked', String(agent.id === initialId))
    btn.append(agentMark(doc, agent.id, false), el(doc, 'span', '', agent.name))
    btn.tabIndex = agent.id === initialId ? 0 : -1
    btn.addEventListener('click', () => pick(btn, agent.id))
    buttons.push(btn)
    row.append(btn)
  }
  function pick(btn: HTMLButtonElement, id: string): void {
    for (const other of buttons) {
      const active = other === btn
      other.classList.toggle('on', active)
      other.setAttribute('aria-checked', String(active))
      other.tabIndex = active ? 0 : -1
    }
    onPick(id)
  }
  // One stop for Tab, and the arrows choose, as in any group of radio buttons.
  row.addEventListener('keydown', (e) => {
    const by = e.key === 'ArrowRight' || e.key === 'ArrowDown' ? 1 : e.key === 'ArrowLeft' || e.key === 'ArrowUp' ? -1 : 0
    const at = buttons.indexOf(doc.activeElement as HTMLButtonElement)
    if (!by || at < 0) return
    e.preventDefault()
    const to = (at + by + buttons.length) % buttons.length
    pick(buttons[to], agents[to].id)
    buttons[to].focus()
  })
  wrap.append(row)
  return { wrap }
}

function buildJobField(doc: Document): { wrap: HTMLElement; input: HTMLTextAreaElement } {
  const wrap = el(doc, 'label', 'nd-field')
  wrap.append(el(doc, 'span', 'nd-label', say('term_the_job')))
  const input = el(doc, 'textarea', 'nd-textarea')
  input.rows = 3
  input.required = true
  input.placeholder = say('term_describe_job')
  wrap.append(input)
  return { wrap, input }
}

function buildBranchField(doc: Document): { wrap: HTMLElement; input: HTMLInputElement } {
  const wrap = el(doc, 'label', 'nd-field')
  wrap.append(el(doc, 'span', 'nd-label', say('term_branch')))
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
): { wrap: HTMLElement; submit: HTMLButtonElement; cancel: HTMLButtonElement } {
  const wrap = el(doc, 'div', 'nd-foot')
  const cancel = el(doc, 'button', 'nd-cancel', say('term_cancel'))
  cancel.type = 'button'
  cancel.addEventListener('click', onCancel)
  const submit = el(doc, 'button', 'nd-submit')
  submit.type = 'button'
  submit.disabled = disabled
  submit.append(el(doc, 'span', '', say('term_start_helper')), el(doc, 'kbd', 'nd-kbd', 'Cmd Enter'))
  submit.addEventListener('click', onSubmit)
  wrap.append(cancel, submit)
  return { wrap, submit, cancel }
}
