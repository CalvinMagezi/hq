// The sidebar as it is drawn: its width, folded or not, and its three sections (floors, agents, helpers). The sums
// are in `sidebar.ts` and `sections.ts`.
import { t as say } from '../../../../hq-web/src/strings'
import { drag } from './drag'
import { icon } from './icons'
import * as sections from './sections'
import * as side from './sidebar'

/** Size in pixels of the disclosure chevron in collapsible section headers. */
const CHEVRON_PX = 10

export interface SidebarDeps {
  /** Tells the shell how wide the sidebar is, so HQ's own pages sit beside it. */
  setWidth(px: number): Promise<unknown>
  /** The width settled: the terminals take the room they now have. */
  settled(): void
}

export class SidebarView {
  private state = side.load(localStorage)
  private parts = sections.load(localStorage)
  /** The newest width not yet given to the shell; only one call is in flight at a time. */
  private wanted: number | undefined
  private telling = false
  /** The grip is being dragged: the terminals keep their size until it lets go. */
  dragging = false

  private readonly app: HTMLElement
  private readonly toggleBtn: HTMLElement
  private readonly blocks: Record<sections.SectionId, HTMLElement>
  private readonly toggles: Record<sections.SectionId, HTMLElement>
  private readonly upper: HTMLElement
  private readonly lower: HTMLElement

  constructor(
    private readonly doc: Document,
    private readonly deps: SidebarDeps,
  ) {
    const $ = (id: string) => doc.getElementById(id) as HTMLElement
    this.app = $('app')
    this.toggleBtn = $('toggle-side')
    this.blocks = { spaces: $('spaces-block'), agents: $('agents-block'), helpers: $('helpers-block') }
    this.toggles = { spaces: $('toggle-spaces'), agents: $('toggle-agents'), helpers: $('toggle-helpers') }
    this.upper = $('sep-spaces-agents')
    this.lower = $('sep-agents-helpers')
    this.toggleBtn.append(icon(doc, 'sidebar', 15))
    this.toggleBtn.addEventListener('click', () => this.toggle())
    for (const id of sections.SECTION_IDS) this.toggles[id].addEventListener('click', () => this.setParts(sections.toggle(this.parts, id)))
    this.bindSeparator(this.upper, 'spaces-agents')
    this.bindSeparator(this.lower, 'agents-helpers')
    this.bindGrip($('side-grip'))
    this.set(this.state, false)
  }

  /** How wide the sidebar is on screen now. */
  get px(): number {
    return side.shown(this.state)
  }

  toggle(): void {
    this.set(side.toggled(this.state))
  }

  /** Unfolds the sidebar and its floors, where the folder field is. */
  revealSpaces(): void {
    if (this.state.collapsed) this.toggle()
    if (this.parts.collapsed.spaces) this.setParts(sections.setCollapsed(this.parts, 'spaces', false))
  }

  /** Draws the sections; also called when the helpers section comes or goes. */
  apply(): void {
    const helpers = !this.blocks.helpers.hidden
    const styles = sections.layoutFor(this.parts, { helpers }, this.state.collapsed)
    for (const id of sections.SECTION_IDS) {
      const st = styles[id]
      const block = this.blocks[id]
      block.classList.toggle('collapsed', st.collapsed)
      block.style.flex = st.flex
      block.style.maxHeight = st.maxHeight
      const btn = this.toggles[id]
      btn.setAttribute('aria-expanded', String(!st.collapsed))
      btn.querySelector('.side-chev')?.replaceChildren(icon(this.doc, st.collapsed ? 'right' : 'down', CHEVRON_PX))
    }
    this.upper.hidden = this.state.collapsed
    this.lower.hidden = this.state.collapsed || !helpers
  }

  private setParts(next: sections.SectionsState, keep = true): void {
    this.parts = next
    this.apply()
    if (keep) sections.save(localStorage, next)
  }

  /** Draws the sidebar at `next` and, unless a drag is still going, keeps it for next time. */
  private set(next: side.Side, keep = true): void {
    this.state = next
    const px = side.shown(next)
    this.app.style.setProperty('--side-w', `${px}px`)
    this.app.classList.toggle('rail', next.collapsed)
    this.apply()
    this.toggleBtn.title = next.collapsed ? say('term_show_sidebar_key') : say('term_hide_sidebar_key')
    this.toggleBtn.setAttribute('aria-label', next.collapsed ? say('term_show_sidebar') : say('term_hide_sidebar'))
    this.wanted = px
    void this.tell()
    if (keep) {
      side.save(localStorage, next)
      this.deps.settled()
    }
  }

  private async tell(): Promise<void> {
    if (this.telling) return
    this.telling = true
    try {
      while (this.wanted !== undefined) {
        const width = this.wanted
        this.wanted = undefined
        await this.deps.setWidth(width).catch(() => undefined)
      }
    } finally {
      this.telling = false
    }
  }

  private bindSeparator(sep: HTMLElement, boundary: sections.SeparatorId): void {
    sep.addEventListener('dblclick', () => this.setParts(sections.resetHeights(this.parts)))
    sep.addEventListener('pointerdown', (down) => {
      const pair = sections.dragTargets(this.parts, boundary, { helpers: !this.blocks.helpers.hidden })
      if (!pair) return
      const [above, below] = pair
      const startAbove = this.blocks[above].getBoundingClientRect().height
      const startBelow = this.blocks[below].getBoundingClientRect().height
      const from = this.parts
      sep.classList.add('active')
      this.app.classList.add('resizing-y')
      drag(
        sep,
        down,
        (e) => this.setParts(sections.resizePair(from, above, below, startAbove, startBelow, e.clientY - down.clientY), false),
        () => {
          sep.classList.remove('active')
          this.app.classList.remove('resizing-y')
          this.setParts(this.parts)
        },
      )
    })
  }

  private bindGrip(grip: HTMLElement): void {
    grip.addEventListener('dblclick', () => this.set({ width: side.DEFAULT, collapsed: false }))
    grip.addEventListener('pointerdown', (down) => {
      const from = this.state
      this.dragging = true
      this.app.classList.add('resizing')
      drag(
        grip,
        down,
        (e) => this.set(side.dragged(from, e.clientX - down.clientX), false),
        () => {
          this.dragging = false
          this.app.classList.remove('resizing')
          this.set(this.state)
        },
      )
    })
  }
}
