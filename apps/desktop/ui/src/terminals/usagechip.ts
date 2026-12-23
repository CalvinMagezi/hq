// The usage chip in the signal bar: what is left of the focused agent's allowance, asked of this computer's own host
// (never HQ).
import { agentMark } from './agentmark'
import { el as h } from './el'
import { UsageWatch, chipFor, readable } from './usage'

export class UsageChip {
  private key = ''
  private kind: string | null = null

  constructor(
    private readonly el: HTMLElement,
    private readonly usage: UsageWatch,
  ) {}

  /** Shows the allowance of an agent of `kind`; `null` when no agent is in front. */
  draw(kind: string | null): void {
    this.kind = kind
    const doc = this.el.ownerDocument
    const reading = this.usage.current(kind)
    if (!kind || !readable(kind)) {
      this.el.hidden = true
      this.key = ''
      return
    }
    // Asked here so a change of focus or a minute passing is enough; the watch decides whether to go to the host.
    if (!doc.hidden) void this.usage.refresh(kind).then((fresh) => fresh && this.draw(this.kind))
    if (!reading) {
      this.el.hidden = true
      return
    }
    const chip = chipFor(kind, reading, Date.now())
    const key = JSON.stringify([kind, chip])
    this.el.hidden = false
    if (key === this.key) return
    this.key = key
    this.el.className = `sig-usage ${chip.tone}${chip.stale ? ' stale' : ''}`
    this.el.title = chip.title
    const parts: Node[] = [agentMark(doc, kind, false), h(doc, 'span', 'u-agent', chip.agent)]
    if (chip.plan) parts.push(h(doc, 'span', 'u-plan', chip.plan))
    for (const b of chip.bars) {
      const gauge = h(doc, 'span', `u-gauge ${b.tone}`, '')
      gauge.style.setProperty('--pct', `${b.pct}%`)
      parts.push(h(doc, 'span', 'u-name', b.name), gauge, h(doc, 'span', `u-val ${b.tone}`, b.value))
    }
    if (chip.bars.length === 0) parts.push(h(doc, 'span', 'u-val unknown', chip.note))
    this.el.replaceChildren(...parts)
  }
}
