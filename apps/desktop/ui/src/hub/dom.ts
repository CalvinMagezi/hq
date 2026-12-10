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

// One dialog serves every confirmation. Escape and the quiet button both keep things as they are.
export function confirmDialog(opts: ConfirmOptions): Promise<boolean> {
  return new Promise((resolve) => {
    $('dlg-title').textContent = opts.title
    $('dlg-body').textContent = opts.body
    const keep = $<HTMLButtonElement>('dlg-keep')
    const act = $<HTMLButtonElement>('dlg-act')
    keep.textContent = opts.keep
    act.textContent = opts.act
    act.className = `a-btn${opts.danger ? ' danger' : ''}`
    show('scrim', true)
    show('dlg', true)
    keep.focus()
    const done = (value: boolean) => {
      show('scrim', false)
      show('dlg', false)
      keep.removeEventListener('click', onKeep)
      act.removeEventListener('click', onAct)
      document.removeEventListener('keydown', onKey)
      resolve(value)
    }
    const onKeep = () => done(false)
    const onAct = () => done(true)
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') done(false)
    }
    keep.addEventListener('click', onKeep)
    act.addEventListener('click', onAct)
    document.addEventListener('keydown', onKey)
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
