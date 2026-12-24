// The calls the Terminals page makes, behind one interface so the page can be run against a mock.
import type { Action, DeskChanges, ModsView, PaneEvent, View } from './types'

export interface Backend {
  /** Starts the terminal host if it is not running. */
  start(): Promise<void>
  view(): Promise<View>
  act(action: Action): Promise<View>
  open(pane: string, rows: number, cols: number): Promise<void>
  input(pane: string, data: string): Promise<void>
  resize(pane: string, rows: number, cols: number): Promise<void>
  detach(pane: string): Promise<void>
  complete(typed: string): Promise<string[]>
  /** The Mac's own folder panel; `null` when it is cancelled. */
  chooseFolder(): Promise<string | null>
  /** Shows a space's folder in Finder. */
  reveal(space: string): Promise<void>
  /** Opens a web link clicked in a terminal, in the browser. The app refuses anything but http and https. */
  openUrl(url: string): Promise<void>
  /** Uncommitted files in a pane's folder, for the End desk dialog. */
  changes(pane: string): Promise<DeskChanges>
  /** Files or folders dropped on the window, with where (in CSS pixels from its top left). */
  onDrop(handler: (paths: string[], x: number, y: number) => void): Promise<() => void>
  /** Tells the shell how wide the sidebar is, so the pages over the stage start where it ends. */
  setSidebar(width: number): Promise<number>
  /** Shows a view of the stage: `terminals`, `hub` or `web:/chat`. */
  show(view: string): Promise<void>
  /** Which view of the stage shows now, in the same words. */
  current(): Promise<string>
  /** The desktop mods in `~/.hq/desktop/mods/`, and the owner's Turn on, Turn off or Not now. */
  mods(): Promise<ModsView>
  setMod(id: string, on: boolean): Promise<ModsView>
  /** Pane output, which menu command was chosen, and which view the stage shows now. Each returns what stops the listening. */
  onPane(handler: (event: PaneEvent) => void): Promise<() => void>
  onCommand(handler: (command: string) => void): Promise<() => void>
  onView(handler: (view: string) => void): Promise<() => void>
  /** The window came to the front, or something else did. The web views share one window, so a page's own focus
   * events cannot say this. */
  onFront(handler: (front: boolean) => void): Promise<() => void>
  /** How many things the web app says wait for the person (what its page title leads with). */
  onWaiting(handler: (waiting: number) => void): Promise<() => void>
  /** One read from this machine's own HQ, by name; HQ's JSON as it came. Fails when HQ cannot be read. */
  hubRead(what: HubRead): Promise<unknown>
  /** What is left of the allowance of the agent kind in the focused pane, read by this computer's own host from the agent's own login. Fails for an agent with no reader. */
  agentUsage(agent: string): Promise<unknown>
  /** Asks HQ one question about a desk, with the text the desk shows; HQ's answer as plain text. Nothing is typed into the desk. */
  hubAsk(question: string, screen: string, label: string): Promise<string>
}

/** The reads the window may ask HQ for (`crates/hq-desktop/src/hub_read.rs`). */
export type HubRead = { kind: 'inbox' } | { kind: 'desks' } | { kind: 'desk_spend' } | { kind: 'shift'; since: number } | { kind: 'hosts' }
