// Shared DOM helpers, confirmations and toasts for the Building window.
import { plainError } from '../plainError'
import { t } from '../../../../hq-web/src/strings'

const MS_PER_SECOND = 1000

export const $ = <T extends HTMLElement>(id: string): T => {
  const node = document.getElementById(id)
  if (!node) throw new Error(`missing #${id}`)
  return node as T
}

export function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  text = '',
  className = '',
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag)
  if (text) node.textContent = text
  if (className) node.className = className
  return node
}

export function button(label: string, onClick: () => void): HTMLButtonElement {
  const b = el('button', label)
  b.type = 'button'
  b.addEventListener('click', onClick)
  return b
}

export function show(id: string, on: boolean) {
  $(id).hidden = !on
}

export function tone(node: HTMLElement, value: string) {
  node.className = `a-state ${value}`
}

export function shortPath(path: string): string {
  return path.replace(/^\/Users\/[^/]+/, '~')
}

export function clock(seconds: number): string {
  return new Date(seconds * MS_PER_SECOND).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })
}

export function message(e: unknown): string {
  return plainError(e)
}

export function card(title: string, state?: HTMLElement): HTMLElement {
  const c = el('div', '', 'a-card')
  const head = el('div', '', 'a-card-head')
  head.append(el('b', title))
  if (state) head.append(state)
  c.append(head)
  return c
}

export function groupHead(title: string, note = ''): HTMLElement {
  const box = el('div')
  box.append(el('div', title, 'a-grp'))
  if (note) box.append(el('p', note, 'hub-why'))
  return box
}

// The amber count on the Coding programs tab: terminals that wait for an answer, and programs that need
// something. Each part is read by a different tab, so neither may draw the badge alone.
const needs = { terminals: 0, programs: 0 }

export function setNeeds(part: keyof typeof needs, n: number) {
  needs[part] = n
  const total = needs.terminals + needs.programs
  $('tab-need').textContent = String(total)
  show('tab-need', total > 0)
}

// A notice stays until the person closes it: it never times out.
export function toast(text: string, label?: string, onAct?: () => void) {
  $('toast-text').textContent = text
  const act = $<HTMLButtonElement>('toast-act')
  act.hidden = !label
  act.textContent = label ?? ''
  act.onclick = () => {
    $('toast').hidden = true
    onAct?.()
  }
  $('toast').hidden = false
}

/** Takes the notice away if it is still this one. */
export function clearToast(text: string) {
  if ($('toast-text').textContent === text) show('toast', false)
}

export function initToast() {
  $('toast-close').textContent = t('close')
  $('toast-close').addEventListener('click', () => ($('toast').hidden = true))
}

export async function guarded(errorId: string, work: () => Promise<void>) {
  try {
    $(errorId).textContent = ''
    await work()
  } catch (e) {
    $(errorId).textContent = message(e)
  }
}

const working = new Set<string>()

/** A button that asks the app for something. A second press while it is still at it does nothing. */
export function onPress(id: string, errorId: string, work: () => Promise<void>) {
  $(id).addEventListener('click', () => {
    if (working.has(id)) return
    working.add(id)
    $(id).setAttribute('aria-busy', 'true')
    void guarded(errorId, work).finally(() => {
      working.delete(id)
      $(id).removeAttribute('aria-busy')
    })
  })
}

export async function copy(text: string, said: string = t('copy_details_copied')) {
  await navigator.clipboard.writeText(text)
  toast(said)
}

export interface ConfirmOptions {
  title: string
  body: string
  keep: string
  act: string
  danger: boolean
}

const FOCUSABLE = 'button, input, select, a[href], summary, [tabindex="0"]'

function focusables(root: HTMLElement): HTMLElement[] {
  return [...root.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((n) => !n.closest('[hidden]') && !(n as HTMLButtonElement).disabled)
}

let closeOpenLayer: (() => void) | undefined

/** Shows a dialog or a sheet over the page. Escape and a click beside it close it, Tab stays inside, and the
 * keyboard goes back to where it was. Returns what closes it. */
export function openLayer(id: string, first: HTMLElement, onClose: () => void = () => {}): () => void {
  closeOpenLayer?.()
  const box = $(id)
  const before = document.activeElement
  const onKey = (e: KeyboardEvent) => {
    if (e.key === 'Escape') return close()
    if (e.key !== 'Tab') return
    const inside = focusables(box)
    const at = inside.indexOf(document.activeElement as HTMLElement)
    e.preventDefault()
    inside[(at + (e.shiftKey ? -1 : 1) + inside.length) % inside.length]?.focus()
  }
  const close = () => {
    if (closeOpenLayer !== close) return
    closeOpenLayer = undefined
    document.removeEventListener('keydown', onKey)
    $('scrim').removeEventListener('click', close)
    show('scrim', false)
    show(id, false)
    if (before instanceof HTMLElement) before.focus()
    onClose()
  }
  closeOpenLayer = close
  document.addEventListener('keydown', onKey)
  $('scrim').addEventListener('click', close)
  show('scrim', true)
  show(id, true)
  first.focus()
  return close
}

// One dialog serves every confirmation. Escape, the quiet button and a click beside it keep things as they are.
export function confirmDialog(opts: ConfirmOptions): Promise<boolean> {
  return new Promise((resolve) => {
    $('dlg-title').textContent = opts.title
    $('dlg-body').textContent = opts.body
    const keep = $<HTMLButtonElement>('dlg-keep')
    const act = $<HTMLButtonElement>('dlg-act')
    keep.textContent = opts.keep
    act.textContent = opts.act
    act.className = `a-btn${opts.danger ? ' danger' : ''}`
    let said = false
    const close = openLayer('dlg', keep, () => resolve(said))
    keep.onclick = close
    act.onclick = () => {
      said = true
      close()
    }
  })
}

// The screen refreshes every few seconds; a list is rebuilt only when it changed, so a half-typed
// digit is not wiped under the person's hands.
const rendered = new Map<string, string>()
export function unchanged(key: string, signature: unknown): boolean {
  const next = JSON.stringify(signature)
  if (rendered.get(key) === next) return true
  rendered.set(key, next)
  return false
}

/** Rebuilds what is inside `id` when `signature` changed. The keyboard goes back to the control in the same place,
 * and folded parts the person opened stay open. */
export function redraw(id: string, signature: unknown, build: () => (Node | string)[]) {
  if (unchanged(id, signature)) return
  const box = $(id)
  const at = box.contains(document.activeElement) ? focusables(box).indexOf(document.activeElement as HTMLElement) : -1
  const open = [...box.querySelectorAll('details')].map((d) => d.open)
  box.replaceChildren(...build())
  box.querySelectorAll('details').forEach((d, i) => (d.open = open[i] ?? false))
  if (at >= 0) focusables(box)[at]?.focus()
}
