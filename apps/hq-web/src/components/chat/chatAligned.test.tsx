import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { RouterProvider, createMemoryHistory, createRootRoute, createRouter } from '@tanstack/react-router'
import { ChatBubble } from './ChatBubble'
import { WorkPane } from './WorkPane'

const read = (p: string) => readFileSync(join(import.meta.dir, p), 'utf8')

/** Renders a view that holds a router link, which needs a router around it. */
async function inRouter(view: ReturnType<typeof createElement>) {
  const router = createRouter({
    routeTree: createRootRoute({ component: () => view }),
    history: createMemoryHistory({ initialEntries: ['/'] }),
  })
  await router.load()
  return renderToStaticMarkup(createElement(RouterProvider, { router }))
}

// web-matches-phone B1: Chat on the shared panes (AlignedChat).
describe('Chat on the panes', () => {
  test('the one chat is the detail pane and the work pane the side pane; search is a sheet, and there is no chats list', () => {
    const view = read('ChatView.tsx')
    expect(view).toContain('<Panes')
    expect(view).toMatch(/detail=\{detail\}[\s\S]*side=\{streamPage \?\? topicPage \?\? \(pane\.open \? side : undefined\)\}/)
    expect(view).not.toMatch(/list=\{|ChatList|NewChatButton|startNewThread|a-ib a-back/)
    expect(view).toContain('<ChatFind')
    expect(read('ChatFind.tsx')).toContain('placement="bottom"')
    // The pane has its own toggle at every width; the old details button hid itself when docked.
    expect(view).toContain("t('chat_pane_toggle')")
    expect(view).not.toContain('a-side-toggle')
    expect(view).not.toMatch(/emerald|amber-|neutral-9|ThreadSidebar|ChatHeader/)
  })
  test('an earlier chat opened from a result says so and is one tap from the main chat', () => {
    const view = read('ChatView.tsx')
    expect(view).toContain('data-testid="chat-earlier-bar"')
    expect(view).toContain("t('chat_back_to_main')")
    // The main chat is never offered Private from here, and no chat is offered Archive or a new name: there is one long chat.
    expect(view).not.toContain('onArchive')
    expect(view).not.toContain('renameChat')
    expect(view).toContain('activeThread && !activeThread.main && (')
  })
  test('a saved reply can be kept as a note or started as a task, with named buttons', () => {
    const bubble = (role: 'user' | 'assistant', handlers: object) =>
      renderToStaticMarkup(createElement(ChatBubble, { message: { id: 'm1', role, content: 'Hello there.', timestamp: 0 }, ...handlers }))
    const reply = bubble('assistant', { onSave() {}, onMakeTask() {} })
    expect(reply).toContain('aria-label="Save to Vault"')
    expect(reply).toContain('aria-label="Make a task"')
    expect(reply).toContain('aria-label="Copy"')
    // No handler, no button: a reply that is still streaming, or a helper's post, is not offered.
    const plain = bubble('assistant', {})
    expect(plain).not.toContain('Save to Vault')
    expect(plain).not.toContain('Make a task')
  })
  test('only HQ\'s own saved replies are offered the two actions', () => {
    const list = read('MessageList.tsx')
    expect(list).toMatch(/save: !!onSave && m\.role === 'assistant' && !liveTurn && saved && !m\.driver/)
    expect(list).toMatch(/makeTask: !!onMakeTask && m\.role === 'assistant' && !liveTurn && saved && !m\.driver/)
  })
  test('the details pane is the design card list, not the old strip', () => {
    const panel = read('SessionsPanel.tsx')
    expect(panel).toContain('className="hq-chat-side"')
    expect(panel).not.toMatch(/neutral-|max-w-4xl|border-white/)
  })
  test('the thread, messages and composer are the design ones (AlignedChat)', () => {
    expect(read('MessageList.tsx')).toContain('a-wrap a-thread')
    const bubble = read('ChatBubble.tsx')
    expect(bubble).toContain("${isUser ? 'a-u' : 'a-a'}")
    expect(bubble).toContain('className="a-meta"')
    expect(bubble).not.toMatch(/rgba\(|backdropFilter|emerald|<User /)
    const comp = read('ChatComposer.tsx')
    for (const part of ['className="a-comp"', 'className="a-comp-in"', 'className="a-comp-field"', '"a-send stop"', '"a-send"']) expect(comp, part).toContain(part)
    expect(comp).not.toMatch(/emerald|amber-500|className="[^"]*hq-composer|hq-field/)
    expect(read('StartScreen.tsx')).toContain('className="a-mark"')
  })
})

describe('A reply reads result first', () => {
  const steps = [
    { toolCallId: 'a', toolName: 'vault_read', status: 'done' as const, startedAt: 0, progressMessages: [], inputArgs: { path: 'Notebooks/Shop/Stock rules.md' }, words: { key: 'note_read_named', params: { note: 'Stock rules' } } },
    { toolCallId: 'c', toolName: 'vault_read', status: 'done' as const, startedAt: 0, progressMessages: [], inputArgs: { path: 'Notebooks/Projects/Unrelated Scope.md' }, words: { key: 'note_read_named', params: { note: 'Unrelated Scope' } } },
    { toolCallId: 'b', toolName: 'vault_write_note', status: 'done' as const, startedAt: 0, progressMessages: [], inputArgs: { path: 'Notebooks/Daily/Steps.md' }, words: { key: 'note_saved_named', params: { note: 'Steps' } } },
  ]
  const html = (live: boolean) =>
    inRouter(
      createElement(
        QueryClientProvider,
        { client: new QueryClient() },
        createElement(ChatBubble, { live, startedAt: 1, onOpenUsed: () => {}, message: { id: 'm', role: 'assistant', content: 'I wrote the steps down from Stock rules.', timestamp: 0, toolSteps: steps } }),
      ),
    )

  test('a saved reply shows its words, then the made card, then one quiet line of steps and sources', async () => {
    const out = await html(false)
    const at = (s: string) => out.indexOf(s)
    // The words render through the markdown viewer, so its box marks where they are.
    expect(at('markdown-viewer')).toBeGreaterThan(-1)
    expect(at('3 steps')).toBeGreaterThan(at('markdown-viewer'))
    expect(at('hq-made')).toBeGreaterThan(at('3 steps'))
    // The steps and the sources share one line, and the old boxed "What I did" row is gone.
    expect(out).toMatch(/hq-foot[\s\S]*3 steps[\s\S]*sources/)
    expect(out).not.toContain('What I did')
    expect(out).toContain('Note · saved to Vault › Daily')
    // The chips under the reply are gone: what it read is one tap away, not always on show.
    expect(out).not.toContain('hq-sources')
    expect(out).not.toContain('Unrelated Scope')
  })
  test('a streaming reply shows one live line above its words and none of the saved extras', async () => {
    const out = await html(true)
    expect(out.match(/class="hq-live"/g)).toHaveLength(1)
    expect(out.indexOf('hq-live')).toBeLessThan(out.indexOf('markdown-viewer'))
    for (const gone of ['3 steps', 'hq-made', 'sources']) expect(out).not.toContain(gone)
  })
  test('the offer is not in the bubble: it has the one slot above the box', () => {
    expect(read('ChatBubble.tsx')).not.toContain('OfferLine')
    expect(read('ChatView.tsx')).toMatch(/<ChatApprovals[\s\S]*?otherwise=\{slotFold \?\? slotOffer \?\? slotBrief\}/)
    expect(read('ChatView.tsx')).toContain('!liveTurn && messages.length > 0')
    expect(read('ChatView.tsx')).not.toContain('<DeskTray')
    expect(read('ChatView.tsx')).not.toContain('hasTray')
    expect(read('ChatComposer.tsx')).not.toContain('hasTray')
  })
  test('resolved approval cards have a dismiss button, auto-dismiss timer, and hide the summary when cleared', () => {
    const approvals = read('ChatApprovals.tsx')
    expect(approvals).toContain('RESOLVED_DISMISS_MS')
    expect(approvals).toContain("t('chat_approval_dismiss'")
    expect(approvals).toContain('className="a-btn quiet compact"')
    expect(approvals).toContain('resolved.length > 0')
    expect(approvals).toContain('clearTimers')
  })
  test('chat approvals refresh on socket events, with slow timers only as a fallback', () => {
    const approvals = read('ChatApprovals.tsx')
    expect(approvals).toContain('useRefreshOn(APPROVAL_EVENTS, refreshList)')
    expect(approvals).toContain('useCatchUp(refreshList)')
    expect(approvals).toContain('usePendingSecrets(')
    expect(approvals).toContain('APPROVALS_FALLBACK_MS = 30_000')
    expect(approvals).not.toContain('4000')
  })
})

describe('the composer', () => {
  test('keeps the Enter rule in a line of hints, with the choice one click away', () => {
    const comp = read('ChatComposer.tsx')
    expect(comp).toContain("'chat_hint_sends'")
    expect(comp).toContain("t('chat_hint_change')")
    expect(comp).not.toContain('type="checkbox"')
  })
  test('hears @ and # and takes a whole reference back with one Backspace', () => {
    const comp = read('ChatComposer.tsx')
    expect(comp).toContain('triggerAt(value, caret)')
    expect(comp).toContain('referenceBefore(value')
    expect(comp).toContain('<TriggerMenu')
  })
})

describe('WorkPane tabs', () => {
  async function renderPane(tab: 'needs' | 'activity' | 'tasks' | 'helpers') {
    const view = createElement(
      QueryClientProvider,
      { client: new QueryClient() },
      createElement(WorkPane, {
        pane: { open: true, tab },
        onTab: () => {},
        onClose: () => {},
        chatHelpers: [
          { id: 'h1', name: 'explorer', goal: 'Check Q3 revenue', status: 'working', background: false },
          { id: 'h2', name: 'coder', goal: 'Draft HTML summary', status: 'done', background: true },
          { id: 'h3', name: 'analyst', goal: 'Review metrics', status: 'needs_look', background: true },
          { id: 'h4', name: 'builder', goal: 'Export report', status: 'failed', background: false, resultLink: 'Exports/2026-11/dash.html' },
        ],
        helpers: createElement('div', null, 'watched'),
      }),
    )
    return inRouter(view)
  }

  test('the pane has four tabs, Needs you first, and no Result or Context tab', async () => {
    const html = await renderPane('helpers')
    const tabs = [...html.matchAll(/role="tab"[^>]*>([^<]*)</g)].map((m) => m[1])
    expect(tabs).toEqual(['Needs you', 'Activity', 'Tasks', 'Helpers'])
    expect(html).not.toContain('Result')
    expect(html).not.toContain('Context')
  })

  test('Helpers tab lists this chat’s sub-agent helpers with role, goal and status', async () => {
    const html = await renderPane('helpers')
    expect(html).toContain('In this chat')
    expect(html).toContain('explorer')
    expect(html).toContain('Check Q3 revenue')
    expect(html).toContain('Working')
    expect(html).toContain('coder')
    expect(html).toContain('Draft HTML summary')
    expect(html).toContain('Done')
    expect(html).toContain('Sent to run in the background')
    expect(html).toContain('Needs a look')
    expect(html).toContain('Failed')
    expect(html).toContain('dash.html')
  })

  test('inner chat step and thinking lists do not trap wheel scroll with overscroll-contain', () => {
    const toolBlock = readFileSync(new URL('./ToolCallBlock.tsx', import.meta.url), 'utf8')
    const thinking = readFileSync(new URL('./ThinkingPanel.tsx', import.meta.url), 'utf8')
    expect(toolBlock).not.toContain('overscroll-contain')
    expect(thinking).not.toContain('overscroll-contain')
  })

  test('FileCard for an .html file opens in the side pane via button when onOpenNote is provided', async () => {
    const { FileCard } = await import('./ReplyExtras')
    const html = renderToStaticMarkup(
      createElement(
        QueryClientProvider,
        { client: new QueryClient() },
        createElement(FileCard, {
          file: { path: 'Exports/2026-11/dash.html', name: 'dash.html', mime: 'text/html', kind: 'file', size: 1024 },
          onOpenNote: () => {},
        }),
      ),
    )
    expect(html).toContain('<button')
    expect(html).toContain('Open')
  })

  test('narrow chat collapses into one top bar without horizontal overflow on message metadata', () => {
    const css = read('chat.css')
    const aligned = read('../../styles/aligned-ui.css')
    const view = read('ChatView.tsx')
    const root = read('../../routes/__root.tsx')
    // Message metadata and hover actions wrap inside bubbles so narrow viewports never get a horizontal scrollbar.
    expect(aligned).toMatch(/\.a-meta\{[^}]*flex-wrap:wrap/)
    expect(css).toMatch(/\.hq-msg-actions\{[^}]*flex-wrap:wrap/)
    expect(css).toContain('@media (hover:none),(pointer:coarse){.hq-msg-actions{display:none}}')
    // With a mouse the actions float over the bubble, so hidden buttons keep no empty row under each message.
    expect(css).toMatch(/@media \(hover:hover\) and \(pointer:fine\)\{\s*\.hq-msg\{position:relative\}\s*\.hq-msg-actions\{position:absolute/)
    // Narrow non-embedded screens hide the duplicate chat pane head and portal panel/needs/lock into .a-top.
    expect(css).toContain('html:not([data-embed="1"]) .hq-chat-head{display:none}')
    expect(css).toContain('.hq-top-chat-actions:not(:empty){display:inline-flex}')
    expect(view).toContain('hq-chat-head')
    expect(view).toContain('useTopBarSlot')
    expect(root).toContain('hq-top-chat-actions')
  })
})
