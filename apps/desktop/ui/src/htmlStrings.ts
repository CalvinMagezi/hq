// Words for the markup. An element names its catalogue key and gets the sentence when the window starts.
import { t, type StringKey } from '../../../hq-web/src/strings'

const ATTRIBUTES = [
  ['data-t-title', 'title'],
  ['data-t-label', 'aria-label'],
  ['data-t-placeholder', 'placeholder'],
] as const

export function fillStrings(root: ParentNode): void {
  for (const el of root.querySelectorAll('[data-t]')) el.textContent = t(el.getAttribute('data-t') as StringKey)
  for (const [from, to] of ATTRIBUTES) {
    for (const el of root.querySelectorAll(`[${from}]`)) el.setAttribute(to, t(el.getAttribute(from) as StringKey))
  }
}
